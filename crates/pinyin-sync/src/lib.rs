//! Google Drive sync, backup and restore for the user dictionary.
//!
//! Uses OAuth 2.0 for desktop apps (loopback redirect + PKCE) and the Drive v3 REST
//! API with the `drive.file` scope, so the IME can only see files it created. Files
//! live in a "RustPinyin" folder in the user's Drive:
//! `userdict.tsv` is the synced copy; `userdict-<date>.tsv` files are backups.
//!
//! Google requires every app to have its own OAuth client. Create a "Desktop app"
//! client in Google Cloud Console, download its JSON and save it as
//! `%APPDATA%\RustPinyin\google_client.json` (see README).
//!
//! Alternatively, with Google Drive for desktop installed, sync can simply use a
//! folder in "My Drive" (`sync_folder.txt` names it): no OAuth client needed.
//!
//! The old Google Pinyin synced through the Google account "ClientLogin" API,
//! which Google shut down; this replaces it.

mod secret;

use pinyin_core::userdict::{UserData, UserStore};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};

pub const CLIENT_FILE: &str = "google_client.json";
pub const TOKEN_FILE: &str = "google_token.bin";
const SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const DRIVE: &str = "https://www.googleapis.com/drive/v3";
const UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3";
const FOLDER_NAME: &str = "RustPinyin";
const SYNC_NAME: &str = "userdict.tsv";

pub type Result<T> = std::result::Result<T, String>;

fn err<E: std::fmt::Display>(ctx: &str) -> impl FnOnce(E) -> String + '_ {
    move |e| format!("{ctx}: {e}")
}

/// The OAuth client from Google Cloud Console.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub client_id: String,
    pub client_secret: String,
}

impl ClientConfig {
    /// Reads the JSON Google Cloud Console offers for download
    /// (`{"installed": {"client_id": ..., "client_secret": ...}}`).
    pub fn load(user_dir: &Path) -> Result<Self> {
        let p = user_dir.join(CLIENT_FILE);
        let text = std::fs::read_to_string(&p).map_err(|_| {
            format!(
                "No Google OAuth client found. Create a 'Desktop app' OAuth client in Google Cloud Console \
                 (APIs & Services > Credentials), enable the Google Drive API, download the JSON and save it as {}",
                p.display()
            )
        })?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let v: Value = serde_json::from_str(text).map_err(err("google_client.json is not valid JSON"))?;
        let c = v.get("installed").or_else(|| v.get("web")).unwrap_or(&v);
        let s = |k: &str| c.get(k).and_then(Value::as_str).map(str::to_string);
        Ok(ClientConfig {
            client_id: s("client_id").ok_or("google_client.json has no client_id")?,
            client_secret: s("client_secret").unwrap_or_default(),
        })
    }
}

/// An authorised Drive connection.
pub struct Drive {
    access_token: String,
}

/// Runs the browser sign-in and stores the refresh token (encrypted with Windows
/// DPAPI for the current user). `open_url` should open the system browser.
pub fn sign_in(user_dir: &Path, open_url: &dyn Fn(&str)) -> Result<()> {
    let client = ClientConfig::load(user_dir)?;
    let listener = TcpListener::bind("127.0.0.1:0").map_err(err("cannot open a local port for sign-in"))?;
    let port = listener.local_addr().map_err(err("local port"))?.port();
    let redirect = format!("http://127.0.0.1:{port}");
    let verifier = random_token(48)?;
    let challenge = base64_url(&sha256(verifier.as_bytes()));
    let state = random_token(16)?;
    let url = format!(
        "{AUTH_URL}?client_id={}&redirect_uri={}&response_type=code&scope={}&code_challenge={}\
         &code_challenge_method=S256&access_type=offline&prompt=consent&state={}",
        enc(&client.client_id),
        enc(&redirect),
        enc(SCOPE),
        challenge,
        state
    );
    eprintln!("Opening your browser to sign in to Google. If it does not open, visit:\n{url}\n");
    open_url(&url);

    let code = loop {
        let (mut stream, _) = listener.accept().map_err(err("sign-in redirect"))?;
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).map_err(err("sign-in redirect"))?;
        // "GET /?state=..&code=.. HTTP/1.1"
        let target = line.split_whitespace().nth(1).unwrap_or("");
        let query = target.split_once('?').map(|x| x.1).unwrap_or("");
        let params: Vec<(String, String)> = query
            .split('&')
            .filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.to_string(), dec(v))))
            .collect();
        let get = |k: &str| params.iter().find(|p| p.0 == k).map(|p| p.1.clone());
        let (status, body, result) = match (get("code"), get("state"), get("error")) {
            (Some(code), Some(s), _) if s == state => ("200 OK", "Signed in. You can close this tab.", Some(Ok(code))),
            (_, _, Some(e)) => ("400 Bad Request", "Sign-in was cancelled.", Some(Err(format!("sign-in failed: {e}")))),
            _ => ("404 Not Found", "", None),
        };
        let page = format!(
            "<!doctype html><meta charset=utf-8><title>Rust Pinyin</title>\
             <body style='font:16px system-ui;margin:3em'>{body}</body>"
        );
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        if let Some(r) = result {
            break r?;
        }
    };

    let resp = post_form(
        TOKEN_URL,
        &[
            ("code", code.as_str()),
            ("client_id", &client.client_id),
            ("client_secret", &client.client_secret),
            ("redirect_uri", &redirect),
            ("grant_type", "authorization_code"),
            ("code_verifier", &verifier),
        ],
    )?;
    let refresh = resp
        .get("refresh_token")
        .and_then(Value::as_str)
        .ok_or("Google did not return a refresh token")?;
    secret::store(&user_dir.join(TOKEN_FILE), refresh.as_bytes()).map_err(err("cannot save the sign-in"))?;
    Ok(())
}

/// Forgets the stored sign-in.
pub fn sign_out(user_dir: &Path) {
    let _ = std::fs::remove_file(user_dir.join(TOKEN_FILE));
}

pub fn is_signed_in(user_dir: &Path) -> bool {
    user_dir.join(TOKEN_FILE).exists()
}

impl Drive {
    /// Connects using the stored sign-in.
    pub fn connect(user_dir: &Path) -> Result<Self> {
        let client = ClientConfig::load(user_dir)?;
        let refresh = secret::load(&user_dir.join(TOKEN_FILE))
            .map_err(|_| "Not signed in to Google Drive. Run `pinyinctl drive sign-in` first.".to_string())?;
        let refresh = String::from_utf8(refresh).map_err(err("stored sign-in is damaged"))?;
        let resp = post_form(
            TOKEN_URL,
            &[
                ("client_id", client.client_id.as_str()),
                ("client_secret", &client.client_secret),
                ("refresh_token", &refresh),
                ("grant_type", "refresh_token"),
            ],
        )?;
        let access_token = resp
            .get("access_token")
            .and_then(Value::as_str)
            .ok_or("Google did not return an access token; try `pinyinctl drive sign-in` again")?
            .to_string();
        Ok(Drive { access_token })
    }

    fn auth(&self) -> String {
        format!("Bearer {}", self.access_token)
    }

    fn get_json(&self, url: &str) -> Result<Value> {
        let mut r = ureq::get(url).header("Authorization", &self.auth()).call().map_err(err("Google Drive request failed"))?;
        let text = r.body_mut().read_to_string().map_err(err("Google Drive response"))?;
        serde_json::from_str(&text).map_err(err("Google Drive response"))
    }

    fn find(&self, q: &str) -> Result<Vec<DriveFile>> {
        let url = format!(
            "{DRIVE}/files?q={}&spaces=drive&fields=files(id,name,modifiedTime,size)&orderBy=modifiedTime%20desc&pageSize=100",
            enc(q)
        );
        let v = self.get_json(&url)?;
        Ok(v.get("files")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(DriveFile::from_json).collect())
            .unwrap_or_default())
    }

    /// The app folder, created on first use.
    pub fn folder(&self) -> Result<String> {
        let q = format!(
            "name = '{FOLDER_NAME}' and mimeType = 'application/vnd.google-apps.folder' and trashed = false"
        );
        if let Some(f) = self.find(&q)?.into_iter().next() {
            return Ok(f.id);
        }
        let body = serde_json::json!({"name": FOLDER_NAME, "mimeType": "application/vnd.google-apps.folder"});
        let mut r = ureq::post(&format!("{DRIVE}/files?fields=id"))
            .header("Authorization", &self.auth())
            .content_type("application/json")
            .send(body.to_string().as_bytes())
            .map_err(err("cannot create the Drive folder"))?;
        let v: Value = serde_json::from_str(&r.body_mut().read_to_string().map_err(err("Drive"))?).map_err(err("Drive"))?;
        v.get("id").and_then(Value::as_str).map(str::to_string).ok_or_else(|| "Drive did not return a folder id".into())
    }

    /// Files in the app folder, newest first.
    pub fn list(&self) -> Result<Vec<DriveFile>> {
        let folder = self.folder()?;
        self.find(&format!("'{folder}' in parents and trashed = false"))
    }

    pub fn download(&self, id: &str) -> Result<Vec<u8>> {
        let mut r = ureq::get(&format!("{DRIVE}/files/{id}?alt=media"))
            .header("Authorization", &self.auth())
            .call()
            .map_err(err("download from Google Drive failed"))?;
        r.body_mut()
            .with_config()
            .limit(256 * 1024 * 1024)
            .read_to_vec()
            .map_err(err("download from Google Drive failed"))
    }

    /// Creates a file in the app folder, or replaces the content of `existing`.
    pub fn upload(&self, name: &str, data: &[u8], existing: Option<&str>) -> Result<String> {
        if let Some(id) = existing {
            ureq::patch(&format!("{UPLOAD}/files/{id}?uploadType=media"))
                .header("Authorization", &self.auth())
                .content_type("text/tab-separated-values; charset=utf-8")
                .send(data)
                .map_err(err("upload to Google Drive failed"))?;
            return Ok(id.to_string());
        }
        let folder = self.folder()?;
        let boundary = format!("rustpinyin{}", random_token(12)?);
        let meta = serde_json::json!({"name": name, "parents": [folder]});
        let mut body = Vec::with_capacity(data.len() + 512);
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta}\r\n\
                 --{boundary}\r\nContent-Type: text/tab-separated-values; charset=utf-8\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let mut r = ureq::post(&format!("{UPLOAD}/files?uploadType=multipart&fields=id"))
            .header("Authorization", &self.auth())
            .content_type(&format!("multipart/related; boundary={boundary}"))
            .send(&body[..])
            .map_err(err("upload to Google Drive failed"))?;
        let v: Value = serde_json::from_str(&r.body_mut().read_to_string().map_err(err("Drive"))?).map_err(err("Drive"))?;
        v.get("id").and_then(Value::as_str).map(str::to_string).ok_or_else(|| "Drive did not return a file id".into())
    }
}

#[derive(Debug, Clone)]
pub struct DriveFile {
    pub id: String,
    pub name: String,
    pub modified: String,
    pub size: u64,
}

impl DriveFile {
    fn from_json(v: &Value) -> Option<Self> {
        Some(DriveFile {
            id: v.get("id")?.as_str()?.to_string(),
            name: v.get("name")?.as_str()?.to_string(),
            modified: v.get("modifiedTime").and_then(Value::as_str).unwrap_or("").to_string(),
            size: v.get("size").and_then(Value::as_str).and_then(|s| s.parse().ok()).unwrap_or(0),
        })
    }
}

/// Where the sync files go: Google's Drive API (needs an OAuth client and sign-in)
/// or a folder that Google Drive for desktop keeps in sync (no setup at all).
enum Remote {
    Api(Drive),
    Folder(PathBuf),
}

impl Remote {
    fn open(user_dir: &Path) -> Result<Remote> {
        if let Some(dir) = sync_folder(user_dir) {
            std::fs::create_dir_all(&dir).map_err(err(&format!("cannot open the sync folder {}", dir.display())))?;
            return Ok(Remote::Folder(dir));
        }
        Ok(Remote::Api(Drive::connect(user_dir)?))
    }

    /// Files, newest first.
    fn list(&self) -> Result<Vec<DriveFile>> {
        match self {
            Remote::Api(d) => d.list(),
            Remote::Folder(dir) => {
                let mut files: Vec<(std::time::SystemTime, DriveFile)> = std::fs::read_dir(dir)
                    .map_err(err("cannot read the sync folder"))?
                    .filter_map(|e| e.ok())
                    .filter_map(|e| {
                        let meta = e.metadata().ok()?;
                        let name = e.file_name().into_string().ok()?;
                        if !meta.is_file() || !name.ends_with(".tsv") {
                            return None;
                        }
                        let modified = meta.modified().ok()?;
                        let unix = modified.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                        Some((
                            modified,
                            DriveFile { id: name.clone(), name, modified: timestamp_name(unix), size: meta.len() },
                        ))
                    })
                    .collect();
                files.sort_by(|a, b| b.0.cmp(&a.0));
                Ok(files.into_iter().map(|(_, f)| f).collect())
            }
        }
    }

    fn read(&self, f: &DriveFile) -> Result<Vec<u8>> {
        match self {
            Remote::Api(d) => d.download(&f.id),
            Remote::Folder(dir) => std::fs::read(dir.join(&f.id)).map_err(err("cannot read from the sync folder")),
        }
    }

    fn write(&self, name: &str, data: &[u8], existing: Option<&DriveFile>) -> Result<()> {
        match self {
            Remote::Api(d) => d.upload(name, data, existing.map(|f| f.id.as_str())).map(|_| ()),
            Remote::Folder(dir) => {
                let tmp = dir.join(format!(".{name}.tmp"));
                std::fs::write(&tmp, data).map_err(err("cannot write to the sync folder"))?;
                std::fs::rename(&tmp, dir.join(name)).map_err(err("cannot write to the sync folder"))
            }
        }
    }

    fn describe(&self) -> String {
        match self {
            Remote::Api(_) => format!("the {FOLDER_NAME} folder in Google Drive"),
            Remote::Folder(d) => d.display().to_string(),
        }
    }
}

pub use pinyin_core::drive_folder::{detect_drive_folders, is_configured, set_sync_folder, sync_folder, FOLDER_FILE};

/// Two-way sync: reads the synced copy, merges it with the local dictionary,
/// saves the result locally and writes it back. Returns (local words, remote
/// words, merged words).
pub fn sync(user_dir: &Path, store: &mut UserStore) -> Result<(usize, usize, usize)> {
    let remote = Remote::open(user_dir)?;
    store.compact().map_err(err("cannot save the local dictionary"))?;
    let files = remote.list()?;
    let remote_file = files.iter().find(|f| f.name == SYNC_NAME);
    let theirs = match remote_file {
        Some(f) => UserData::from_tsv(&String::from_utf8_lossy(&remote.read(f)?)),
        None => UserData::default(),
    };
    // Drive for desktop keeps both copies of a conflicting edit as
    // "userdict (1).tsv": fold those in too.
    let mut merged = store.data().merge(&theirs);
    let mut remote_n = theirs.entries.len();
    if let Remote::Folder(dir) = &remote {
        for f in files.iter().filter(|f| f.name.starts_with("userdict (") && f.name.ends_with(").tsv")) {
            if let Ok(bytes) = remote.read(f) {
                let extra = UserData::from_tsv(&String::from_utf8_lossy(&bytes));
                remote_n += extra.entries.len();
                merged = merged.merge(&extra);
                let _ = std::fs::remove_file(dir.join(&f.id));
            }
        }
    }
    let local_n = store.data().entries.len();
    let counts = (local_n, remote_n, merged.entries.len());
    store.replace_all(merged).map_err(err("cannot save the merged dictionary"))?;
    remote.write(SYNC_NAME, store.data().to_tsv().as_bytes(), remote_file)?;
    std::fs::write(user_dir.join("last_sync.txt"), pinyin_core::userdict::now_unix().to_string()).ok();
    Ok(counts)
}

/// Saves a dated backup copy. Returns where it went.
pub fn backup(user_dir: &Path, store: &mut UserStore) -> Result<String> {
    let remote = Remote::open(user_dir)?;
    store.compact().map_err(err("cannot save the local dictionary"))?;
    let name = format!("userdict-{}.tsv", timestamp_name(pinyin_core::userdict::now_unix()));
    remote.write(&name, store.data().to_tsv().as_bytes(), None)?;
    Ok(format!("{name} in {}", remote.describe()))
}

/// Sync files and backups, newest first.
pub fn list(user_dir: &Path) -> Result<Vec<DriveFile>> {
    Remote::open(user_dir)?.list()
}

/// Restores from a file by name (or the newest backup when `None`), merging
/// it into the local dictionary unless `replace` is set. Returns the file used.
pub fn restore(user_dir: &Path, store: &mut UserStore, name: Option<&str>, replace: bool) -> Result<String> {
    let remote = Remote::open(user_dir)?;
    let files = remote.list()?;
    let file = match name {
        Some(n) => files.iter().find(|f| f.name == n).ok_or_else(|| format!("no file named {n} in {}", remote.describe()))?,
        None => files
            .iter()
            .find(|f| f.name.starts_with("userdict-"))
            .or_else(|| files.iter().find(|f| f.name == SYNC_NAME))
            .ok_or_else(|| format!("no backups found in {}", remote.describe()))?,
    };
    let data = UserData::from_tsv(&String::from_utf8_lossy(&remote.read(file)?));
    let merged = if replace { data } else { store.data().merge(&data) };
    store.replace_all(merged).map_err(err("cannot save the dictionary"))?;
    Ok(file.name.clone())
}

fn post_form(url: &str, form: &[(&str, &str)]) -> Result<Value> {
    let body = form.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&");
    let resp = ureq::post(url)
        .config()
        .http_status_as_error(false)
        .build()
        .content_type("application/x-www-form-urlencoded")
        .send(body.as_bytes());
    let mut r = resp.map_err(err("cannot reach Google"))?;
    let status = r.status().as_u16();
    let text = r.body_mut().read_to_string().map_err(err("Google response"))?;
    let v: Value = serde_json::from_str(&text).map_err(|_| format!("Google returned HTTP {status}"))?;
    if status >= 400 {
        let msg = v.get("error_description").or_else(|| v.get("error")).and_then(Value::as_str).unwrap_or("unknown error");
        return Err(format!("Google sign-in error (HTTP {status}): {msg}"));
    }
    Ok(v)
}

/// Percent-encodes for URLs and forms.
pub fn enc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn sha256(data: &[u8]) -> Vec<u8> {
    use sha2::Digest;
    sha2::Sha256::digest(data).to_vec()
}

fn base64_url(data: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

fn random_token(bytes: usize) -> Result<String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(err("no system randomness"))?;
    Ok(base64_url(&buf))
}

/// "20261218-221431" in UTC.
pub fn timestamp_name(unix: u64) -> String {
    let days = (unix / 86400) as i64;
    let secs = unix % 86400;
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

/// Where sync files live by default.
pub fn user_dir() -> PathBuf {
    pinyin_core::default_dirs().1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_sync_merges_and_backs_up() {
        use pinyin_core::syllable::parse_key;
        use pinyin_core::userdict::Op;
        let base = std::env::temp_dir().join(format!("rp-folder-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (pc1, pc2, shared) = (base.join("pc1"), base.join("pc2"), base.join("My Drive").join("RustPinyin"));
        for pc in [&pc1, &pc2] {
            set_sync_folder(pc, Some(&shared)).unwrap();
        }
        assert_eq!(sync_folder(&pc1).as_deref(), Some(shared.as_path()));
        let mut a = UserStore::open(&pc1);
        a.record(Op::Add, "張三豐", &parse_key("zhang san feng").unwrap());
        let mut b = UserStore::open(&pc2);
        b.record(Op::Add, "絕絕子", &parse_key("jue jue zi").unwrap());
        sync(&pc1, &mut a).unwrap();
        let (_, remote, merged) = sync(&pc2, &mut b).unwrap();
        assert_eq!((remote, merged), (1, 2));
        sync(&pc1, &mut a).unwrap();
        assert_eq!(a.data().entries.len(), 2);
        let name = backup(&pc1, &mut a).unwrap();
        assert!(name.starts_with("userdict-"));
        assert!(list(&pc1).unwrap().iter().any(|f| f.name == "userdict.tsv"));
        set_sync_folder(&pc1, None).unwrap();
        assert!(sync_folder(&pc1).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn encoding() {
        assert_eq!(enc("a b/中"), "a%20b%2F%E4%B8%AD");
        assert_eq!(dec("a%20b%2F%E4%B8%AD+c"), "a b/中 c");
        assert_eq!(dec("100%"), "100%");
    }

    #[test]
    fn dates() {
        assert_eq!(timestamp_name(0), "19700101-000000");
        assert_eq!(timestamp_name(1797632071), "20261218-221431");
    }

    #[test]
    fn client_json() {
        let c = ClientConfig::parse(r#"{"installed":{"client_id":"abc.apps.googleusercontent.com","client_secret":"s"}}"#).unwrap();
        assert_eq!(c.client_id, "abc.apps.googleusercontent.com");
        assert!(ClientConfig::parse("{}").is_err());
    }

    #[test]
    fn pkce_shape() {
        let t = random_token(48).unwrap();
        assert_eq!(t.len(), 64);
        assert_eq!(base64_url(&sha256(b"abc")).len(), 43);
    }
}
