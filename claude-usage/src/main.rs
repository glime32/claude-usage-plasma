// claude-usage: Claude usage (5 h session + week) for the Plasma widget,
// plus PC and phone notifications when a limit resets.
//
// No daemon: the widget runs this from time to time (every 10 to 30 min), scripts too.
// Rust port of the old Python script: same files, same JSON, a few ms of CPU.
//
// Whoever asks gets the last known numbers at once when they are under 5 min old. They
// come from the API, or from the Claude Code windows themselves (see `absorb`). Only one
// of us calls the API at a time, and after a failure the wait doubles each time.
//
//   claude-usage            -> one JSON line (read by the widget)
//   claude-usage --cache    -> same line from the last known numbers, at once, no network
//   claude-usage --frais    -> same line, asked by a click: a number over 1 min old is renewed
//   claude-usage --status   -> human summary
//   claude-usage --journal  -> who asked, how many API calls, how many failed
//   claude-usage --projets [--jours N] [--json]
//                           -> points of the week spent by each project (window title), by day
//   claude-usage --tours TITRE [--jours N]
//                           -> each message sent to the windows with that title and its cost
//   claude-usage --estimation
//                           -> when the 5 h and the week will be full at the current pace
//   claude-usage --test     -> test notification on the PC and the phone
//   claude-usage --agenda [client_secret.json]
//                           -> connect Google Calendar once (browser), then sync now
//
// Google Calendar: one event in the primary calendar at each weekly reset, and at
// the 5 h reset only once the 5 h limit hit 100 %. Our events carry a private
// "claude-usage" property; anything without it is never changed or deleted.

mod estimation;
mod projets;

use serde_json::{json, Map, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const TOKEN_URL: &str = "https://platform.claude.com/v1/oauth/token";
const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e"; // Claude Code's
const UA: &str = "claude-usage-widget/2.0";
const NTFY_MAX_DELAY: f64 = (3 * 86400 - 900) as f64; // ntfy.sh schedules at most 3 days ahead
// Seconds between two API calls while no Claude window gives the numbers. The API never
// said how often it may be asked, and the limit is shared with every Claude Code window.
const PACE: f64 = 300.0;
const PACE_MAX: f64 = 1800.0;
const FRESH_CLICK: f64 = 60.0;
const NO_NET: &str = "pas de réseau";
const FLOOR: f64 = 30.0; // never two API calls closer than this
const LOCK_WAIT: f64 = 14.0; // someone else is calling the API: wait for its answer, not longer
const JOURNAL_MAX: u64 = 200_000;

const GOOGLE_AUTH: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN: &str = "https://oauth2.googleapis.com/token";
const EVENTS: &str = "https://www.googleapis.com/calendar/v3/calendars/primary/events";
const SCOPE: &str = "https://www.googleapis.com/auth/calendar.events.owned";
const USAGE_PAGE: &str = "https://claude.ai/settings/usage";
const MARK: &str = "claude-usage";

const WINDOWS: [(&str, &str, &str); 2] = [
    ("five_hour", "Claude : session réinitialisée", "Ta limite de session (5 h) est revenue à 0 %"),
    ("seven_day", "Claude : semaine réinitialisée", "Ta limite hebdomadaire est revenue à 0 %"),
];

struct Paths {
    cred: PathBuf,
    conf: PathBuf,
    google: PathBuf,
    sdir: PathBuf,
    state: PathBuf,
    feed: PathBuf,
    journal: PathBuf,
}

fn paths() -> Paths {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let xdg = |var: &str, def: &str| match std::env::var(var) {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => home.join(def),
    };
    let sdir = xdg("XDG_STATE_HOME", ".local/state").join("claude-usage");
    let cdir = xdg("XDG_CONFIG_HOME", ".config").join("claude-usage");
    Paths {
        cred: home.join(".claude/.credentials.json"),
        conf: cdir.join("config.json"),
        google: cdir.join("google.json"),
        state: sdir.join("state.json"),
        // written by the status line of the Claude Code windows (claude-hook --ligne)
        feed: match std::env::var("XDG_RUNTIME_DIR") {
            Ok(v) if !v.is_empty() => PathBuf::from(v).join("claude-usage/fenetres.json"),
            _ => sdir.join("fenetres.json"),
        },
        journal: sdir.join("journal.tsv"),
        sdir,
    }
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn load(path: &Path) -> Map<String, Value> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

fn save(path: &Path, obj: &Value) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let mut f = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(serde_json::to_string(obj)?.as_bytes())?;
    drop(f);
    fs::rename(tmp, path)
}

fn lock(path: &Path) -> std::io::Result<File> {
    let f = OpenOptions::new().write(true).create(true).truncate(false).open(path)?;
    unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) };
    Ok(f) // released when dropped
}

fn lock_within(path: &Path, secs: f64) -> Option<File> {
    let f = OpenOptions::new().write(true).create(true).truncate(false).open(path).ok()?;
    let end = now() + secs;
    loop {
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Some(f);
        }
        if now() >= end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

struct Resp {
    code: u16,
    body: Vec<u8>,
    after: Option<f64>, // Retry-After, in seconds
}

// curl reads its whole request from stdin (-K -), so tokens never show up in `ps`.
fn http(url: &str, data: Option<&Value>, headers: &[(&str, String)], timeout: u32) -> Result<(u16, Vec<u8>), String> {
    let method = if data.is_some() { "POST" } else { "GET" };
    request(method, url, data.map(|d| ("application/json", d.to_string())), headers, timeout)
}

fn request(method: &str, url: &str, body: Option<(&str, String)>, headers: &[(&str, String)], timeout: u32) -> Result<(u16, Vec<u8>), String> {
    call(method, url, body, headers, timeout).map(|r| (r.code, r.body))
}

fn call(method: &str, url: &str, body: Option<(&str, String)>, headers: &[(&str, String)], timeout: u32) -> Result<Resp, String> {
    let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let mut cfg = format!(
        "url = {}\nrequest = {method}\nsilent\nconnect-timeout = 6\nmax-time = {timeout}\nwrite-out = \"\\n%{{http_code}} %header{{retry-after}}\"\n",
        quote(url)
    );
    cfg += &format!("header = {}\n", quote(&format!("User-Agent: {UA}")));
    for (k, v) in headers {
        cfg += &format!("header = {}\n", quote(&format!("{k}: {v}")));
    }
    if let Some((ctype, d)) = body {
        cfg += &format!("header = {}\n", quote(&format!("Content-Type: {ctype}")));
        cfg += &format!("data-binary = {}\n", quote(&d));
    }
    let mut child = Command::new("curl")
        .args(["-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("curl : {e}"))?;
    child.stdin.take().unwrap().write_all(cfg.as_bytes()).map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let body = out.stdout;
    let tail = body.iter().rposition(|&b| b == b'\n').map(|cut| (cut, String::from_utf8_lossy(&body[cut + 1..]).into_owned()));
    let mut words = tail.as_ref().map(|t| t.1.split_whitespace()).into_iter().flatten();
    let code: u16 = words.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    if code == 0 {
        return Err(if out.status.code() == Some(28) { "pas de réponse à temps" } else { NO_NET }.into());
    }
    let after = words.next().and_then(|s| s.parse::<f64>().ok()).filter(|a| *a > 0.0);
    Ok(Resp { code, body: body[..tail.unwrap().0].to_vec(), after })
}

// ISO 8601 -> epoch rounded to the minute (the API returns varying microseconds)
fn ts(iso: &str) -> Option<i64> {
    let b = iso.as_bytes();
    let num = |a: usize, n: usize| iso.get(a..a + n)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, s) = (num(0, 4)?, num(5, 2)?, num(8, 2)?, num(11, 2)?, num(14, 2)?, num(17, 2)?);
    let mut i = 19;
    let mut frac = 0.0;
    if b.get(i) == Some(&b'.') {
        let start = i;
        i += 1;
        while b.get(i).is_some_and(|c| c.is_ascii_digit()) {
            i += 1;
        }
        frac = iso[start..i].parse::<f64>().unwrap_or(0.0);
    }
    let offset = match b.get(i) {
        Some(b'+') | Some(b'-') => {
            let sign = if b[i] == b'-' { -1 } else { 1 };
            sign * (num(i + 1, 2)? * 3600 + num(i + 4, 2)? * 60)
        }
        _ => 0,
    };
    // days since 1970-01-01 (Howard Hinnant's civil algorithm)
    let yy = if mo <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let t = (days * 86400 + h * 3600 + mi * 60 + s - offset) as f64 + frac;
    Some(((t / 60.0).round_ties_even() * 60.0) as i64)
}

fn local(t: i64) -> libc::tm {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let tt = t as libc::time_t;
    unsafe { libc::localtime_r(&tt, &mut tm) };
    tm
}

fn hm(t: i64) -> String {
    let tm = local(t);
    format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
}

enum Fail {
    Rate(Option<f64>),
    Net(String),
    Token(String),
    Other(String),
}

impl Fail {
    fn kind(&self) -> &'static str {
        match self {
            Fail::Rate(_) => "429",
            Fail::Net(_) => "reseau",
            Fail::Token(_) => "jeton",
            Fail::Other(_) => "autre",
        }
    }

    fn text(&self) -> String {
        match self {
            Fail::Rate(_) => "trop de requêtes".into(),
            Fail::Net(e) | Fail::Token(e) | Fail::Other(e) => e.chars().take(120).collect(),
        }
    }

    // Seconds without calling the API after the n-th failure in a row: each one waits
    // twice as long as the one before. The network one starts short: after a resume
    // the Wi-Fi is back within seconds.
    fn wait(&self, n: u32) -> f64 {
        let grow = |first: f64, cap: f64| (first * 2f64.powi(n.clamp(1, 12) as i32 - 1)).min(cap);
        match self {
            Fail::Net(_) => grow(20.0, 600.0),
            Fail::Rate(after) => grow(300.0, 3600.0).max(after.unwrap_or(0.0).min(6.0 * 3600.0)),
            Fail::Token(_) => grow(600.0, 3600.0),
            Fail::Other(_) => grow(120.0, 1800.0),
        }
    }
}

// Who launched us, for the journal: the widget, or the script a shell is running.
fn who() -> String {
    let mut pid = unsafe { libc::getppid() } as i64;
    for _ in 0..4 {
        let comm = fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default().trim().to_string();
        let raw = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let args: Vec<String> = raw.split(|b| *b == 0).map(|a| String::from_utf8_lossy(a).into_owned()).collect();
        let shell = matches!(comm.as_str(), "bash" | "sh" | "zsh" | "dash");
        let inline = shell && args.iter().skip(1).take_while(|a| a.starts_with('-')).any(|a| a.contains('c'));
        if inline || matches!(comm.as_str(), "timeout" | "nice" | "env") {
            let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            match stat.rsplit(") ").next().and_then(|s| s.split(' ').nth(1)).and_then(|s| s.parse().ok()) {
                Some(up) if up > 1 => pid = up,
                _ => return comm,
            }
            continue;
        }
        if shell {
            if let Some(script) = args.iter().skip(1).find(|a| !a.starts_with('-') && !a.is_empty()) {
                return script.rsplit('/').next().unwrap_or(script).chars().take(40).collect();
            }
        }
        return if comm == "plasmashell" { "widget".into() } else { comm };
    }
    "?".into()
}

// One line per launch and per API call, so the failures can be counted afterwards.
fn note(p: &Paths, what: &str, result: &str, ms: f64) {
    static WHO: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    if fs::metadata(&p.journal).is_ok_and(|m| m.len() > JOURNAL_MAX) {
        let _ = fs::rename(&p.journal, p.journal.with_extension("1.tsv"));
    }
    if let Ok(mut f) = OpenOptions::new().append(true).create(true).mode(0o600).open(&p.journal) {
        let _ = writeln!(f, "{}\t{}\t{what}\t{result}\t{}", now() as i64, WHO.get_or_init(who), ms as i64);
    }
}

fn cred_stamp(p: &Paths) -> i64 {
    fs::metadata(&p.cred)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// Token: we read Claude Code's; if it expired (overnight), refresh it exactly
// like a second Claude Code window would, then write it back.
// `refused`: a token the API just answered 401 to; only another one will do.
fn token(p: &Paths, refused: Option<&str>) -> Result<String, Fail> {
    let good = |o: &Value| {
        let a = o["accessToken"].as_str().unwrap_or("");
        !a.is_empty() && Some(a) != refused && o["expiresAt"].as_f64().unwrap_or(0.0) > now() * 1000.0 + 60_000.0
    };
    let access = |o: &Value| o["accessToken"].as_str().unwrap_or_default().to_string();
    let read = || -> Result<Value, Fail> {
        let text = fs::read_to_string(&p.cred).map_err(|_| Fail::Token("pas connecté : lance `claude` une fois".into()))?;
        serde_json::from_str(&text).map_err(|_| Fail::Other("identifiants illisibles".into()))
    };
    let cred = read()?;
    let o = &cred["claudeAiOauth"];
    if access(o).is_empty() {
        return Err(Fail::Token("pas connecté : lance `claude` une fois".into()));
    }
    if good(o) {
        return Ok(access(o));
    }
    if refused.is_some() {
        return Err(Fail::Token("jeton refusé par l'API (401) : lance `claude` une fois".into()));
    }
    let _lk = lock(&p.sdir.join("refresh.lock")).map_err(|e| Fail::Other(e.to_string()))?;
    let cred = read()?;
    let o = &cred["claudeAiOauth"];
    if good(o) {
        return Ok(access(o)); // refreshed meanwhile by Claude Code
    }
    let used = o["refreshToken"].as_str().unwrap_or_default().to_string();
    if used.is_empty() {
        return Err(Fail::Token("jeton expiré : lance `claude` une fois".into()));
    }
    let scopes: Vec<&str> = o["scopes"].as_array().map(|a| a.iter().filter_map(|s| s.as_str()).collect()).unwrap_or_default();
    let body = json!({
        "grant_type": "refresh_token",
        "refresh_token": used,
        "client_id": CLIENT_ID,
        "scope": scopes.join(" "),
    });
    let t0 = now();
    let r = call("POST", TOKEN_URL, Some(("application/json", body.to_string())), &[], 15);
    let ms = (now() - t0) * 1000.0;
    let r = match r {
        Ok(r) => r,
        Err(e) => {
            note(p, "jeton", if e.contains("temps") { "delai" } else { "reseau" }, ms);
            return Err(Fail::Net(e));
        }
    };
    note(p, "jeton", &r.code.to_string(), ms);
    if r.code != 200 {
        // a Claude Code window may have renewed it at the same moment: then its token is in the file
        let cred = read()?;
        if good(&cred["claudeAiOauth"]) {
            return Ok(access(&cred["claudeAiOauth"]));
        }
        return Err(match r.code {
            429 => Fail::Rate(r.after),
            500.. => Fail::Other(format!("serveur du jeton : HTTP {}", r.code)),
            st => Fail::Token(format!("jeton refusé ({st}) : lance `claude` une fois")),
        });
    }
    let d: Value = serde_json::from_slice(&r.body).map_err(|e| Fail::Other(e.to_string()))?;
    let new_access = d["access_token"].as_str().ok_or_else(|| Fail::Other("réponse du jeton illisible".into()))?.to_string();
    let t = now() * 1000.0;
    let mut cred = read()?;
    let o = cred["claudeAiOauth"].as_object_mut().ok_or_else(|| Fail::Other("identifiants illisibles".into()))?;
    if o.get("refreshToken").and_then(|v| v.as_str()) != Some(used.as_str()) {
        return Ok(new_access); // Claude Code wrote a newer token: leave it alone
    }
    o.insert("accessToken".into(), json!(new_access));
    o.insert("refreshToken".into(), json!(d["refresh_token"].as_str().unwrap_or(&used)));
    o.insert("expiresAt".into(), json!((t + d["expires_in"].as_f64().unwrap_or(0.0) * 1000.0) as i64));
    if let Some(r) = d["refresh_token_expires_in"].as_f64().filter(|r| *r != 0.0) {
        o.insert("refreshTokenExpiresAt".into(), json!((t + r * 1000.0) as i64));
    }
    if let Some(sc) = d["scope"].as_str().filter(|s| !s.is_empty()) {
        o.insert("scopes".into(), json!(sc.split_whitespace().collect::<Vec<_>>()));
    }
    save(&p.cred, &cred).map_err(|e| Fail::Other(e.to_string()))?;
    Ok(new_access)
}

fn fetch(p: &Paths) -> Result<Value, Fail> {
    let mut tok = token(p, None)?;
    for first in [true, false] {
        let headers = [
            ("Authorization", format!("Bearer {tok}")),
            ("anthropic-beta", "oauth-2025-04-20".to_string()),
            ("Accept", "application/json".to_string()),
        ];
        let t0 = now();
        let r = call("GET", USAGE_URL, None, &headers, 10);
        let ms = (now() - t0) * 1000.0;
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                note(p, "usage", if e.contains("temps") { "delai" } else { "reseau" }, ms);
                return Err(Fail::Net(e));
            }
        };
        note(p, "usage", &r.code.to_string(), ms);
        match r.code {
            200 => return serde_json::from_slice(&r.body).map_err(|e| Fail::Other(format!("réponse illisible : {e}"))),
            429 => return Err(Fail::Rate(r.after)),
            // a window renewed the token between our read and our call: take the one in the file, once
            401 if first => tok = token(p, Some(&tok))?,
            401 => return Err(Fail::Token("jeton refusé par l'API (401) : lance `claude` une fois".into())),
            st => return Err(Fail::Other(format!("API usage : HTTP {st}"))),
        }
    }
    unreachable!()
}

fn desktop(title: &str, body: &str) {
    let _ = Command::new("notify-send")
        .args(["-a", "Claude", "-i", "chronometer", title, body])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

// ntfy push. With `at`, the ntfy server sends it at that exact time,
// so it arrives even if the PC is off by then.
fn phone(cfg: &Map<String, Value>, title: &str, body: &str, at: Option<i64>) -> bool {
    let Some(topic) = cfg.get("ntfy_topic").and_then(|t| t.as_str()).filter(|t| !t.is_empty()) else {
        return false;
    };
    let mut msg = json!({"topic": topic, "title": title, "message": body,
                         "tags": ["arrows_counterclockwise"], "click": "https://claude.ai"});
    if let Some(at) = at {
        msg["delay"] = json!(at.to_string());
    }
    let server = cfg.get("ntfy_server").and_then(|s| s.as_str()).filter(|s| !s.is_empty()).unwrap_or("https://ntfy.sh");
    matches!(http(server, Some(&msg), &[], 10), Ok((200, _)))
}

fn obj<'a>(st: &'a mut Map<String, Value>, k: &str) -> &'a mut Map<String, Value> {
    let v = st.entry(k).or_insert_with(|| json!({}));
    if !v.is_object() {
        *v = json!({});
    }
    v.as_object_mut().unwrap()
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect::<Vec<_>>().join("&")
}

fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => match s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                Some(v) => {
                    out.push(v);
                    i += 2;
                }
                None => out.push(b'%'),
            },
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn b64url(data: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..=c.len() {
            s.push(A[(n >> (18 - 6 * k) & 63) as usize] as char);
        }
    }
    s
}

fn random(n: usize) -> Result<Vec<u8>, String> {
    let mut b = vec![0u8; n];
    File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(|e| e.to_string())?;
    Ok(b)
}

fn sha256(s: &str) -> Option<Vec<u8>> {
    let mut c = Command::new("sha256sum").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().ok()?;
    c.stdin.take()?.write_all(s.as_bytes()).ok()?;
    let hex = String::from_utf8(c.wait_with_output().ok()?.stdout).ok()?;
    (0..32).map(|i| hex.get(2 * i..2 * i + 2).and_then(|h| u8::from_str_radix(h, 16).ok())).collect()
}

fn utc(t: i64) -> String {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let tt = t as libc::time_t;
    unsafe { libc::gmtime_r(&tt, &mut tm) };
    format!("{}-{:02}-{:02}T{:02}:{:02}:{:02}Z", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

fn str_of(m: &Map<String, Value>, k: &str) -> String {
    m.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

// One-time Google consent: loopback redirect + PKCE, as Google wants for desktop apps.
fn connect(p: &Paths, client: Option<&str>) -> Result<(), String> {
    let mut g = load(&p.google);
    if let Some(f) = client {
        let c = Value::Object(load(Path::new(f)));
        let c = if c["installed"].is_object() { &c["installed"] } else { &c };
        let (Some(id), Some(secret)) = (c["client_id"].as_str(), c["client_secret"].as_str()) else {
            return Err("fichier client OAuth illisible (il faut un client « Application de bureau »)".into());
        };
        g = Map::new();
        g.insert("client_id".into(), json!(id));
        g.insert("client_secret".into(), json!(secret));
    }
    let (id, secret) = (str_of(&g, "client_id"), str_of(&g, "client_secret"));
    if id.is_empty() {
        return Err("donne le fichier du client OAuth : claude-usage --agenda client_secret….json".into());
    }
    let srv = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let redirect = format!("http://127.0.0.1:{}", srv.local_addr().map_err(|e| e.to_string())?.port());
    let verifier = b64url(&random(32)?);
    let challenge = b64url(&sha256(&verifier).ok_or("sha256sum introuvable")?);
    let state = b64url(&random(12)?);
    let url = format!(
        "{GOOGLE_AUTH}?{}",
        form(&[
            ("client_id", &id),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("scope", SCOPE),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("state", &state),
            ("access_type", "offline"),
            ("prompt", "consent"),
        ])
    );
    println!("Autorise l'accès dans le navigateur (sinon ouvre ce lien) :\n{url}\n");
    let _ = Command::new("xdg-open").arg(&url).stdout(Stdio::null()).stderr(Stdio::null()).spawn();

    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(1800));
        eprintln!("Agenda : pas de réponse du navigateur en 30 min, relance claude-usage --agenda");
        std::process::exit(1);
    });
    let code = loop {
        let (mut s, _) = srv.accept().map_err(|e| e.to_string())?;
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let mut buf = [0u8; 8192];
        let n = s.read(&mut buf).unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]).into_owned();
        let query = req.split_whitespace().nth(1).and_then(|p| p.split_once('?')).map(|x| x.1).unwrap_or("");
        let get = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).map(dec);
        let (msg, done) = match (get("code"), get("error")) {
            (Some(c), _) if get("state").as_deref() == Some(state.as_str()) => {
                ("C'est fait : claude-usage peut écrire dans ton agenda. Tu peux fermer cet onglet.", Some(Ok(c)))
            }
            (_, Some(e)) => ("Accès refusé, rien n'a changé.", Some(Err(format!("Google a répondu : {e}")))),
            _ => ("", None),
        };
        let resp = if msg.is_empty() {
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
        } else {
            let page = format!("<!doctype html><meta charset=utf-8><title>claude-usage</title><body style=\"background:#000;color:#ddd;font:18px sans-serif;padding:40px\">{msg}");
            format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len())
        };
        let _ = s.write_all(resp.as_bytes());
        if let Some(r) = done {
            break r?;
        }
    };

    let body = form(&[
        ("code", &code),
        ("client_id", &id),
        ("client_secret", &secret),
        ("redirect_uri", &redirect),
        ("grant_type", "authorization_code"),
        ("code_verifier", &verifier),
    ]);
    let (st, resp) = request("POST", GOOGLE_TOKEN, Some(("application/x-www-form-urlencoded", body)), &[], 30)?;
    let d: Value = serde_json::from_slice(&resp).unwrap_or(Value::Null);
    let Some(refresh) = d["refresh_token"].as_str().filter(|s| !s.is_empty()) else {
        return Err(format!("Google n'a pas donné d'accès durable (HTTP {st} {})", d["error"].as_str().unwrap_or("")));
    };
    if !d["scope"].as_str().unwrap_or("").contains("calendar") {
        return Err("la case « Google Agenda » n'était pas cochée : relance et coche-la".into());
    }
    g.insert("refresh_token".into(), json!(refresh));
    g.insert("access_token".into(), json!(d["access_token"]));
    g.insert("expires".into(), json!(now() as i64 + d["expires_in"].as_i64().unwrap_or(3600)));
    save(&p.google, &Value::Object(g)).map_err(|e| e.to_string())
}

// Err((true, …)) = Google withdrew the access: stop trying until --agenda again.
fn google_token(p: &Paths) -> Result<String, (bool, String)> {
    let mut g = load(&p.google);
    let access = str_of(&g, "access_token");
    if !access.is_empty() && g.get("expires").and_then(|v| v.as_f64()).unwrap_or(0.0) > now() + 60.0 {
        return Ok(access);
    }
    let (id, secret, refresh) = (str_of(&g, "client_id"), str_of(&g, "client_secret"), str_of(&g, "refresh_token"));
    if refresh.is_empty() {
        return Err((true, "agenda pas branché : claude-usage --agenda".into()));
    }
    let body = form(&[("client_id", &id), ("client_secret", &secret), ("refresh_token", &refresh), ("grant_type", "refresh_token")]);
    let (st, resp) = request("POST", GOOGLE_TOKEN, Some(("application/x-www-form-urlencoded", body)), &[], 20).map_err(|e| (false, e))?;
    let d: Value = serde_json::from_slice(&resp).unwrap_or(Value::Null);
    let Some(access) = d["access_token"].as_str().filter(|_| st == 200) else {
        let e = format!("Google refuse le jeton (HTTP {st} {})", d["error"].as_str().unwrap_or(""));
        return Err((st == 400 || st == 401, e));
    };
    g.insert("access_token".into(), json!(access));
    g.insert("expires".into(), json!(now() as i64 + d["expires_in"].as_i64().unwrap_or(3600)));
    let _ = save(&p.google, &Value::Object(g));
    Ok(access.to_string())
}

fn cal(tok: &str, method: &str, url: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
    let auth = [("Authorization", format!("Bearer {tok}"))];
    let (st, b) = request(method, url, body.map(|v| ("application/json", v.to_string())), &auth, 20)?;
    Ok((st, serde_json::from_slice(&b).unwrap_or(Value::Null)))
}

fn cal_err(what: &str, st: u16, d: &Value) -> String {
    let m: String = d["error"]["message"].as_str().unwrap_or("").chars().take(80).collect();
    format!("Google Agenda, {what} : HTTP {st} {m}")
}

fn event(k: &str, title: &str, r: i64) -> Value {
    json!({
        "summary": title,
        "description": format!("Ton utilisation : {USAGE_PAGE}\n\nAjouté tout seul par claude-usage, sur le PC."),
        "start": {"dateTime": utc(r)},
        "end": {"dateTime": utc(r)},
        "colorId": "3",
        "transparency": "transparent",
        "reminders": {"useDefault": false},
        "extendedProperties": {"private": {MARK: k}},
    })
}

fn ours(ev: &Value, k: &str) -> bool {
    ev["extendedProperties"]["private"][MARK].as_str() == Some(k)
}

// Our own ids (base32hex: a-v and digits), so a lost state.json never makes a duplicate.
fn create(tok: &str, k: &str, title: &str, r: i64) -> Result<String, String> {
    let id = format!("claudeusage{}{r}", if k == "five_hour" { "cinqh" } else { "semaine" });
    let mut ev = event(k, title, r);
    ev["id"] = json!(id);
    let (st, d) = cal(tok, "POST", EVENTS, Some(&ev))?;
    if st == 200 {
        return Ok(id);
    }
    if st != 409 {
        return Err(cal_err("création", st, &d));
    }
    let url = format!("{EVENTS}/{id}"); // already exists, maybe deleted earlier: bring it back
    let (st, cur) = cal(tok, "GET", &url, None)?;
    if st != 200 || !ours(&cur, k) {
        return Err(cal_err("événement déjà là sans notre marque", st, &cur));
    }
    ev["status"] = json!("confirmed");
    let (st, d) = cal(tok, "PUT", &url, Some(&ev))?;
    if st == 200 { Ok(id) } else { Err(cal_err("remise en place", st, &d)) }
}

fn moveto(tok: &str, id: &str, k: &str, title: &str, r: i64) -> Result<String, String> {
    let url = format!("{EVENTS}/{id}");
    let (st, cur) = cal(tok, "GET", &url, None)?;
    if st == 404 || st == 410 || cur["status"] == "cancelled" || (st == 200 && !ours(&cur, k)) {
        return create(tok, k, title, r);
    }
    if st != 200 {
        return Err(cal_err("lecture", st, &cur));
    }
    let (st, d) = cal(tok, "PATCH", &url, Some(&json!({"start": {"dateTime": utc(r)}, "end": {"dateTime": utc(r)}})))?;
    if st == 200 { Ok(id.to_string()) } else { Err(cal_err("déplacement", st, &d)) }
}

fn remove(tok: &str, id: &str, k: &str) -> Result<&'static str, String> {
    let url = format!("{EVENTS}/{id}");
    let (st, cur) = cal(tok, "GET", &url, None)?;
    if st == 404 || st == 410 || cur["status"] == "cancelled" {
        return Ok("déjà plus dans l'agenda");
    }
    if st != 200 {
        return Err(cal_err("lecture", st, &cur));
    }
    if !ours(&cur, k) {
        return Ok("pas touché, l'événement n'a pas la marque claude-usage");
    }
    let (st, d) = cal(tok, "DELETE", &url, None)?;
    if st == 204 || st == 410 { Ok("retiré de l'agenda") } else { Err(cal_err("suppression", st, &d)) }
}

type Todo = (&'static str, &'static str, Option<i64>, Option<String>);

// What the calendar should change: window, title, wanted reset time, event we already have.
fn agenda_plan(st: &mut Map<String, Value>, t: f64) -> Vec<Todo> {
    let mut todo = Vec::new();
    for (k, title, _) in WINDOWS {
        let last = st.get("last").and_then(|l| l.get(k)).cloned().unwrap_or(json!({}));
        let (u, r) = (last["u"].as_f64().unwrap_or(0.0), last["r"].as_i64());
        let have = obj(st, "agenda").get(k).cloned().unwrap_or(json!({}));
        let (had_r, had_id) = (have["r"].as_i64(), have["id"].as_str().map(String::from));
        if had_r.is_some_and(|hr| hr as f64 <= t) {
            obj(st, "agenda").remove(k); // reset passed: the event stays as history
            continue;
        }
        let want = if k == "five_hour" { r.filter(|&r| u >= 100.0 || had_r == Some(r)) } else { r };
        if want != had_r {
            todo.push((k, title, want, had_id));
        }
    }
    todo
}

// A failure is retried later, never sooner than 10 min after it.
fn agenda(p: &Paths, st: &mut Map<String, Value>, t: f64) -> Vec<String> {
    let mut log = Vec::new();
    if !p.google.exists() || obj(st, "agenda").get("off").and_then(|v| v.as_bool()) == Some(true) {
        return log;
    }
    let todo = agenda_plan(st, t);
    if todo.is_empty() {
        obj(st, "agenda").remove("err");
        return log;
    }
    let tok = match google_token(p) {
        Ok(tok) => tok,
        Err((gone, e)) => {
            if gone {
                obj(st, "agenda").insert("off".into(), json!(true));
                desktop("Claude : agenda débranché", "Google a retiré l'accès. Pour le rebrancher : claude-usage --agenda");
            }
            obj(st, "agenda").insert("err".into(), json!(e));
            log.push(e);
            return log;
        }
    };
    let mut err = String::new();
    for (k, title, want, had_id) in todo {
        let res = match (want, had_id.as_deref()) {
            (Some(r), id) => match id {
                None => create(&tok, k, title, r),
                Some(id) => moveto(&tok, id, k, title, r),
            }
            .map(|id| {
                let moved = had_id.as_deref() == Some(id.as_str());
                obj(st, "agenda").insert(k.into(), json!({"id": id, "r": r}));
                format!("{} {}", if moved { "déplacé au" } else { "ajouté le" }, quand(r))
            }),
            (None, Some(id)) => remove(&tok, id, k).map(|m| {
                obj(st, "agenda").remove(k);
                m.to_string()
            }),
            (None, None) => continue,
        };
        match res {
            Ok(m) => log.push(format!("{title} : {m}")),
            Err(e) => {
                log.push(e.clone());
                err = e;
            }
        }
    }
    if err.is_empty() {
        obj(st, "agenda").remove("err");
    } else {
        obj(st, "agenda").insert("err".into(), json!(err));
    }
    log
}

fn quand(r: i64) -> String {
    const DAYS: [&str; 7] = ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."];
    let tm = local(r);
    format!("{} {:02}/{:02} {:02}:{:02}", DAYS[tm.tm_wday as usize], tm.tm_mday, tm.tm_mon + 1, tm.tm_hour, tm.tm_min)
}

fn num(st: &Map<String, Value>, k: &str) -> f64 {
    st.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0)
}

fn window(st: &Map<String, Value>, k: &str) -> (f64, Option<i64>) {
    let w = st.get("last").and_then(|l| l.get(k)).cloned().unwrap_or(Value::Null);
    (w["u"].as_f64().unwrap_or(0.0), w["r"].as_i64())
}

// The Claude Code windows get the same two numbers with each of their answers, and their
// status line drops them in a file: no API call needed while one of them works.
// Inside one period usage only grows, so a lower number from an idle window is ignored.
// After an early reset ("chute", see `poll`) it is the old, higher one that is ignored.
fn absorb(st: &mut Map<String, Value>, feed: &Map<String, Value>, t: f64) -> bool {
    let ft = num(feed, "t");
    let newer = ft > num(st, "t");
    if ft < num(st, "t") || ft > t + 60.0 {
        return false;
    }
    let (mut changed, mut old) = (false, false);
    let secs = t - num(st, "t");
    // the 5 h moved on: this reading is later than ours, even if its week is lower
    let latest = match (feed.get("five_hour").map(|f| (f["u"].as_f64(), f["r"].as_i64())), window(st, "five_hour")) {
        (Some((Some(_), Some(fr))), (_, None)) => fr as f64 > t,
        (Some((Some(fu), Some(fr))), (su, Some(sr))) => fr > sr + 120 || ((fr - sr).abs() <= 120 && fu > su),
        _ => false,
    };
    for (k, _, _) in WINDOWS {
        let Some(f) = feed.get(k) else { continue };
        let (Some(fu), Some(fr)) = (f["u"].as_f64(), f["r"].as_i64()) else { continue };
        if fr as f64 <= t {
            continue;
        }
        let (su, sr) = window(st, k);
        let chute = st.get("chute").and_then(|c| c[k].as_i64());
        if chute.is_some_and(|c| (fr - c).abs() <= 120) && estimation::perime(su, fu, secs) {
            old = true;
            continue;
        }
        let new = match sr {
            Some(sr) if k == "seven_day" && latest && (fr - sr).abs() <= 120 && fu < su - 3.0 => {
                obj(st, "chute").insert(k.into(), json!(sr));
                Some((fu, sr))
            }
            Some(sr) if (fr - sr).abs() <= 120 => (fu > su).then_some((fu, sr)),
            Some(sr) if fr < sr => None,
            _ => Some((fu, fr)),
        };
        if let Some((u, r)) = new {
            obj(st, "last").insert(k.into(), json!({"u": u, "r": r}));
            changed = true;
        }
    }
    if changed {
        st.remove("calm");
    }
    // an old number says nothing about now: the API is asked at the usual pace
    if !old && (changed || newer) {
        st.insert("t".into(), json!(ft as i64));
        st.insert("src".into(), json!("fenetres"));
    }
    changed
}

fn snapshot(p: &Paths, t: f64) -> (Map<String, Value>, bool) {
    let mut st = load(&p.state);
    let changed = absorb(&mut st, &load(&p.feed), t);
    (st, changed)
}

fn reset_due(st: &Map<String, Value>, t: f64) -> bool {
    WINDOWS.iter().any(|(k, _, _)| window(st, k).1.is_some_and(|r| r as f64 <= t))
}

// How old the number may get before the API is asked again. Usage that did not move at the
// last calls is asked less often (5, 10, then 15 min); a click asks after a minute.
fn fresh(st: &Map<String, Value>, click: bool) -> f64 {
    if click {
        return FRESH_CLICK;
    }
    num(st, "pace").max(PACE) * (1.0 + num(st, "calm").min(2.0))
}

fn api_due(p: &Paths, st: &Map<String, Value>, t: f64, click: bool) -> bool {
    if t - num(st, "t") < fresh(st, click) || t - num(st, "tried") < FLOOR {
        return false;
    }
    if t >= num(st, "next") {
        return true;
    }
    match st.get("why").and_then(|v| v.as_str()) {
        Some("jeton") => cred_stamp(p) != num(st, "cred") as i64, // Claude Code wrote a new token
        Some("reseau") => click,
        _ => false,
    }
}

// "Too many requests" doubles the pace; 24 good answers in a row bring it back a minute.
fn learn(st: &mut Map<String, Value>, refused: bool) {
    let mut pace = num(st, "pace").max(PACE);
    let mut good = num(st, "good") + 1.0;
    if refused {
        (pace, good) = ((pace * 2.0).min(PACE_MAX), 0.0);
    } else if good >= 24.0 && pace > PACE {
        (pace, good) = (pace - 60.0, 0.0);
    }
    if pace > PACE {
        st.insert("pace".into(), json!(pace as i64));
        st.insert("good".into(), json!(good as i64));
    } else {
        st.remove("pace");
        st.remove("good");
    }
}

fn rounded(st: &Map<String, Value>) -> Vec<(i64, Option<i64>)> {
    WINDOWS.iter().map(|(k, _, _)| window(st, k)).map(|(u, r)| (u.round_ties_even() as i64, r)).collect()
}

// Windows that reached their reset time -> PC notification (works offline).
fn resets(st: &mut Map<String, Value>, cfg: &Map<String, Value>, t: f64) {
    for (k, title, body) in WINDOWS {
        let (u, r) = window(st, k);
        let Some(r) = r.filter(|&r| r as f64 <= t) else { continue };
        if obj(st, "notified").get(k).and_then(|v| v.as_i64()) != Some(r) {
            obj(st, "notified").insert(k.into(), json!(r));
            if u > 0.0 {
                let msg = format!("{body} à {}.", hm(r));
                if cfg.get("desktop").and_then(|v| v.as_bool()).unwrap_or(true) {
                    desktop(title, &msg);
                }
                // could not be scheduled earlier: sent now
                if obj(st, "pushed").get(k).and_then(|v| v.as_i64()) != Some(r) && phone(cfg, title, &msg, None) {
                    obj(st, "pushed").insert(k.into(), json!(r));
                }
            }
        }
        obj(st, "last").insert(k.into(), json!({"u": 0, "r": null}));
    }
}

fn poll(p: &Paths, st: &mut Map<String, Value>) {
    let mut got = fetch(p);
    // right after a resume the Wi-Fi needs a few seconds: not a failure yet
    if num(st, "fails") == 0.0 {
        for pause in [3, 4] {
            if !matches!(&got, Err(Fail::Net(e)) if e == NO_NET) {
                break;
            }
            std::thread::sleep(Duration::from_secs(pause));
            got = fetch(p);
        }
    }
    let t = now();
    st.insert("tried".into(), json!(t as i64));
    match got {
        Ok(data) => {
            let before = rounded(st);
            for (k, _, _) in WINDOWS {
                let w = &data[k];
                let mut u = w["utilization"].as_f64().unwrap_or(0.0);
                let mut r = w["resets_at"].as_str().and_then(ts);
                if r.is_some_and(|r| r as f64 <= t) {
                    (u, r) = (0.0, None);
                }
                // lower with the same reset time: reset early
                let (vu, vr) = window(st, k);
                if let (Some(r), Some(vr)) = (r, vr) {
                    if (r - vr).abs() <= 120 && u < vu - 3.0 {
                        obj(st, "chute").insert(k.into(), json!(r));
                    }
                }
                obj(st, "last").insert(k.into(), json!({"u": u, "r": r}));
            }
            st.insert("t".into(), json!(t as i64));
            st.insert("src".into(), json!("api"));
            st.insert("err".into(), json!(""));
            st.insert("rl".into(), json!(false));
            for k in ["why", "next", "fails", "cred"] {
                st.remove(k);
            }
            let calm = if rounded(st) == before { num(st, "calm") as i64 + 1 } else { 0 };
            st.insert("calm".into(), json!(calm));
            learn(st, false);
        }
        Err(f) => {
            if matches!(f, Fail::Rate(_)) {
                learn(st, true);
            }
            let n = num(st, "fails") as u32 + 1;
            st.insert("fails".into(), json!(n));
            st.insert("why".into(), json!(f.kind()));
            st.insert("next".into(), json!((t + f.wait(n)) as i64));
            st.insert("err".into(), json!(f.text()));
            st.insert("rl".into(), json!(matches!(f, Fail::Rate(_))));
            if matches!(f, Fail::Token(_)) {
                st.insert("cred".into(), json!(cred_stamp(p)));
            }
        }
    }
}

// Phone notifications still to schedule at a reset time (the ntfy server keeps them).
fn to_push(cfg: &Map<String, Value>, st: &Map<String, Value>, t: f64) -> Vec<(&'static str, &'static str, String, i64)> {
    if cfg.get("ntfy_topic").and_then(|v| v.as_str()).is_none_or(str::is_empty) {
        return Vec::new();
    }
    WINDOWS
        .iter()
        .filter_map(|(k, title, body)| {
            let (u, r) = window(st, k);
            let r = r.filter(|&r| r as f64 > t && r as f64 - t <= NTFY_MAX_DELAY)?;
            let pushed = st.get("pushed").and_then(|m| m.get(*k)).and_then(|v| v.as_i64());
            (u > 0.0 && pushed != Some(r)).then(|| (*k, *title, format!("{body} à {}.", hm(r)), r))
        })
        .collect()
}

fn extras_due(p: &Paths, cfg: &Map<String, Value>, st: &mut Map<String, Value>, t: f64) -> bool {
    let mut due = !to_push(cfg, st, t).is_empty();
    if p.google.exists() {
        let a = st.get("agenda").cloned().unwrap_or(Value::Null);
        let plan = agenda_plan(st, t);
        due |= !plan.is_empty() && a["off"] != true && a["retry"].as_f64().unwrap_or(0.0) <= t;
    }
    due
}

// Phone and calendar, in a process of its own: whoever asked for the numbers has them already,
// and the lock is not held while ntfy or Google answer.
fn suite(p: &Paths, cfg: &Map<String, Value>) {
    let Some(_one) = lock_within(&p.sdir.join("suite.lock"), 0.0) else { return };
    let t = now();
    let st = load(&p.state);
    let mut pushed = Vec::new();
    for (k, title, msg, r) in to_push(cfg, &st, t) {
        if phone(cfg, title, &msg, Some(r)) {
            pushed.push((k, r));
        }
    }
    let mut ag = st.clone();
    agenda(p, &mut ag, t);
    if ag.get("agenda").is_some_and(|a| a.get("err").is_some()) {
        obj(&mut ag, "agenda").insert("retry".into(), json!(t as i64 + 600));
    } else if let Some(a) = ag.get_mut("agenda").and_then(|a| a.as_object_mut()) {
        a.remove("retry");
    }
    let _lk = lock(&p.sdir.join("run.lock"));
    let mut cur = load(&p.state);
    for (k, r) in pushed {
        obj(&mut cur, "pushed").insert(k.into(), json!(r));
    }
    if let Some(a) = ag.remove("agenda") {
        cur.insert("agenda".into(), a);
    }
    let _ = save(&p.state, &Value::Object(cur));
}

// Under the lock: only one of us calls the API, the others take its answer.
fn work(p: &Paths, cfg: &Map<String, Value>, click: bool) -> (Map<String, Value>, bool) {
    let t = now();
    let (mut st, _) = snapshot(p, t);
    resets(&mut st, cfg, t);
    let called = api_due(p, &st, t, click);
    if called {
        poll(p, &mut st);
    }
    let t = now();
    let more = t - num(&st, "suite") >= 120.0 && extras_due(p, cfg, &mut st, t);
    if more {
        st.insert("suite".into(), json!(t as i64));
    }
    let _ = save(&p.state, &Value::Object(st.clone()));
    if more {
        if let Ok(me) = std::env::current_exe() {
            let _ = Command::new(me)
                .arg("--suite")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn();
        }
    }
    (st, called)
}

// The line the widget reads. An API failure only counts while no newer number came in.
// One line each time a number moves (t, 5 h %, its reset, week %, its reset): what
// --projets needs to know what a point of the week is worth. Only the end of the file is read.
fn historique(p: &Paths, st: &Map<String, Value>) {
    let (u5, r5) = window(st, "five_hour");
    let (u7, r7) = window(st, "seven_day");
    if r7.is_none() && r5.is_none() {
        return;
    }
    let ligne = format!("{}\t{}\t{}\t{}", u5, r5.unwrap_or(0), u7, r7.unwrap_or(0));
    let f = p.sdir.join("historique.tsv");
    let mut fin = String::new();
    if let Ok(mut h) = File::open(&f) {
        use std::io::{Seek, SeekFrom};
        let n = h.metadata().map(|m| m.len()).unwrap_or(0);
        let _ = h.seek(SeekFrom::Start(n.saturating_sub(200)));
        let _ = h.read_to_string(&mut fin);
    }
    let dernier = fin.lines().last().and_then(|l| l.split_once('\t')).map(|x| x.1).unwrap_or("");
    if dernier == ligne {
        return;
    }
    if let Ok(mut h) = OpenOptions::new().append(true).create(true).mode(0o600).open(&f) {
        let _ = writeln!(h, "{}\t{ligne}", num(st, "t") as i64);
    }
}

fn line(st: &Map<String, Value>, t: f64) -> Value {
    let shown = |k: &str| match window(st, k) {
        (_, Some(r)) if r as f64 <= t => (0, 0),
        (u, r) if st.get("last").and_then(|l| l.get(k)).is_some_and(|w| w["u"].is_number()) => (u.round_ties_even() as i64, r.unwrap_or(0)),
        _ => (-1, 0),
    };
    let ((s, sr), (w, wr)) = (shown("five_hour"), shown("seven_day"));
    let failed = num(st, "tried") > num(st, "t");
    let mut err = st.get("err").and_then(|v| v.as_str()).filter(|_| failed).unwrap_or("").to_string();
    let wait = if failed { (num(st, "next") - t).max(0.0).ceil() as i64 } else { 0 };
    if wait > 60 {
        err += &format!(", nouvel essai à {}", hm(num(st, "next") as i64));
    }
    json!({
        "ok": err.is_empty(), "e": err, "rl": failed && st.get("rl").and_then(|v| v.as_bool()).unwrap_or(false),
        "t": num(st, "t") as i64, "s": s, "sr": sr, "w": w, "wr": wr, "n": wait,
    })
}

fn ago(secs: f64) -> String {
    match secs as i64 {
        s if s < 90 => "à l'instant".into(),
        s if s < 5400 => format!("il y a {} min", (s + 30) / 60),
        s if s < 2 * 86400 => format!("il y a {} h", (s + 1800) / 3600),
        s => format!("il y a {} j", s / 86400),
    }
}

fn status(p: &Paths, st: &Map<String, Value>, out: &Value) {
    let row = |name: &str, u: &Value, r: i64, day: bool| {
        let mut l = format!("{name} : {u} %");
        if r != 0 {
            l += &format!("  (réinit. {})", if day { quand(r) } else { hm(r) });
        }
        l
    };
    println!("{}", row("Session ", &out["s"], out["sr"].as_i64().unwrap_or(0), false));
    println!("{}", row("Semaine ", &out["w"], out["wr"].as_i64().unwrap_or(0), true));
    if let Some(e) = out["e"].as_str().filter(|e| !e.is_empty()) {
        println!("Erreur  : {e}");
    }
    if num(st, "t") > 0.0 {
        let by = if st.get("src").and_then(|v| v.as_str()) == Some("fenetres") { "une fenêtre Claude" } else { "l'API" };
        println!("Relevé   : {}, par {by}", ago(now() - num(st, "t")));
    }
    if p.google.exists() {
        let a = st.get("agenda").cloned().unwrap_or(Value::Null);
        let mut l: Vec<String> = WINDOWS
            .iter()
            .filter_map(|(k, _, _)| a[k]["r"].as_i64().map(|r| format!("{} {}", if *k == "five_hour" { "5 h" } else { "semaine" }, quand(r))))
            .collect();
        if a["off"] == true {
            l = vec!["débranché, relance claude-usage --agenda".into()];
        } else if l.is_empty() {
            l.push("branché, aucun événement à venir".into());
        }
        if let Some(e) = a["err"].as_str() {
            l.push(format!("erreur : {e}"));
        }
        println!("Agenda   : {}", l.join(" | "));
    }
}

fn journal(p: &Paths) {
    let mut text = fs::read_to_string(p.journal.with_extension("1.tsv")).unwrap_or_default();
    text += &fs::read_to_string(&p.journal).unwrap_or_default();
    let rows: Vec<Vec<&str>> = text.lines().map(|l| l.split('\t').collect::<Vec<_>>()).filter(|r| r.len() == 5).collect();
    let Some(first) = rows.first().and_then(|r| r[0].parse::<i64>().ok()) else {
        println!("Journal vide : il se remplit à chaque lancement de claude-usage.");
        return;
    };
    let label = |code: &str, n: usize| match code {
        "200" => if n > 1 { "réussis" } else { "réussi" }.to_string(),
        "429" => "« trop de requêtes »".to_string(),
        "400" | "401" => format!("jeton refusé ({code})"),
        "reseau" => "sans réseau".to_string(),
        "delai" => "sans réponse à temps".to_string(),
        c => format!("HTTP {c}"),
    };
    let count = |rows: &[&Vec<&str>], col: usize| {
        let mut c: Vec<(String, usize)> = Vec::new();
        for r in rows {
            match c.iter_mut().find(|(k, _)| k == r[col]) {
                Some(e) => e.1 += 1,
                None => c.push((r[col].to_string(), 1)),
            }
        }
        c.sort_by(|a, b| b.1.cmp(&a.1));
        c
    };
    let asked: Vec<&Vec<&str>> = rows.iter().filter(|r| r[2] != "jeton").collect();
    let calls: Vec<&Vec<&str>> = rows.iter().filter(|r| r[2] == "usage").collect();
    let tokens: Vec<&Vec<&str>> = rows.iter().filter(|r| r[2] == "jeton").collect();
    let s = |n: usize| if n > 1 { "s" } else { "" };
    println!("Depuis le {} : {} demande{}, {} appel{} à l'API", quand(first), asked.len(), s(asked.len()), calls.len(), s(calls.len()));
    if !calls.is_empty() {
        let mut ok: Vec<i64> = calls.iter().filter(|r| r[3] == "200").filter_map(|r| r[4].parse().ok()).collect();
        ok.sort();
        let parts: Vec<String> = count(&calls, 3).iter().map(|(k, n)| format!("{n} {}", label(k, *n))).collect();
        let med = ok.get(ok.len() / 2).map(|ms| format!(" ; réponse en {} ms (médiane)", ms)).unwrap_or_default();
        println!("Appels à l'API : {}{med}", parts.join(", "));
    }
    if !tokens.is_empty() {
        let parts: Vec<String> = count(&tokens, 3).iter().map(|(k, n)| format!("{n} {}", label(k, *n))).collect();
        println!("Renouvellements du jeton : {}", parts.join(", "));
    }
    let waited = asked.iter().filter(|r| r[2] == "attente").count();
    if waited > 0 {
        println!("Réponses données sans attendre un appel en cours : {waited}");
    }
    let parts: Vec<String> = count(&asked, 1).iter().take(8).map(|(k, n)| format!("{k} {n}")).collect();
    println!("Qui demande : {}", parts.join(", "));
    let pace = num(&load(&p.state), "pace").max(PACE) / 60.0;
    let slowed = if pace > PACE / 60.0 { " (ralenti après un « trop de requêtes »)" } else { "" };
    println!(
        "Rythme : sans chiffre des fenêtres Claude, un appel toutes les {pace:.0} min{slowed}, {:.0} min quand l'usage ne bouge pas",
        pace * 3.0
    );
    let bad: Vec<&Vec<&str>> = rows.iter().filter(|r| r[2] != "cache" && r[2] != "attente" && r[3] != "200").collect();
    if !bad.is_empty() {
        println!("Derniers échecs :");
        for r in bad.iter().rev().take(10).rev() {
            let when = r[0].parse::<i64>().map(quand).unwrap_or_default();
            println!("  {when}  {} ({})  {}", label(r[3], 1), r[2], r[1]);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    let p = paths();
    let cfg = load(&p.conf);
    if has("--test") {
        desktop("Claude : test", "Les notifications PC marchent.");
        let ok = phone(&cfg, "Claude : test", "Les notifications téléphone marchent.", None);
        println!("PC : envoyé | téléphone : {}", if ok { "envoyé" } else { "échec (topic ntfy manquant ou pas de réseau)" });
        return;
    }
    let _ = fs::create_dir_all(&p.sdir);
    if has("--journal") {
        return journal(&p);
    }
    if has("--projets") || has("--tours") {
        // read through « | head »: stop quietly when the reader goes away
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    }
    if let Some(i) = args.iter().position(|a| a == "--rejeu") {
        return estimation::rejeu(Path::new(args.get(i + 1).map(String::as_str).unwrap_or("")));
    }
    if has("--projets") {
        return projets::projets(&p, &snapshot(&p, now()).0, &args);
    }
    if let Some(i) = args.iter().position(|a| a == "--tours") {
        let titre = args.get(i + 1).cloned().unwrap_or_else(|| "Coordination".into());
        let jours = args.iter().position(|a| a == "--jours").and_then(|j| args.get(j + 1)).and_then(|s| s.parse().ok()).unwrap_or(3);
        return projets::tours(&p, &snapshot(&p, now()).0, &titre, jours);
    }
    if has("--suite") {
        return suite(&p, &cfg);
    }
    if let Some(i) = args.iter().position(|a| a == "--agenda") {
        let file = args.get(i + 1).map(String::as_str);
        if file.is_some() || !p.google.exists() {
            if let Err(e) = connect(&p, file) {
                eprintln!("Agenda : {e}");
                std::process::exit(1);
            }
            println!("Agenda Google branché.");
        }
        // sync from the last known usage, without calling the usage API
        let _lk = lock(&p.sdir.join("run.lock"));
        let mut st = load(&p.state);
        if file.is_some() {
            obj(&mut st, "agenda").remove("off");
        }
        obj(&mut st, "agenda").remove("retry");
        let log = agenda(&p, &mut st, now());
        let _ = save(&p.state, &Value::Object(st));
        println!("{}", if log.is_empty() { "Agenda : rien à changer.".to_string() } else { log.join("\n") });
        return;
    }

    // Nothing to do (fresh numbers, no reset reached): answer at once, no lock, no network.
    let t = now();
    let click = has("--frais");
    let (mut st, changed) = snapshot(&p, t);
    let mut how = "cache";
    if !has("--cache") && (changed || reset_due(&st, t) || api_due(&p, &st, t, click)) {
        match lock_within(&p.sdir.join("run.lock"), LOCK_WAIT) {
            Some(_lk) => {
                let (new, called) = work(&p, &cfg, click);
                st = new;
                if called {
                    how = "";
                }
            }
            None => {
                st = snapshot(&p, now()).0;
                how = "attente";
            }
        }
    }
    if !how.is_empty() {
        note(&p, how, &format!("{}", (now() - num(&st, "t")) as i64), 0.0);
    }
    historique(&p, &st);
    let mut out = line(&st, now());
    let t = now() as i64;
    let n = |k: &str| out[k].as_i64().unwrap_or(0);
    let est = estimation::estimer(&estimation::lire(&p.sdir.join("historique.tsv")), t, (n("s") as f64, n("sr")), (n("w") as f64, n("wr")));
    if has("--estimation") {
        println!("{}", estimation::texte(est, t));
    } else if has("--status") {
        status(&p, &st, &out);
    } else {
        // the widget watches this file to see a new number without launching us
        out["f"] = json!(p.feed.to_string_lossy());
        out["est"] = estimation::json(est, t);
        println!("{out}");
    }
}

#[cfg(test)]
mod tests {
    // reference values computed with Python's datetime.fromisoformat
    #[test]
    fn iso_dates() {
        assert_eq!(super::ts("2026-11-09T14:00:00.123456+00:00"), Some(1794232800));
        assert_eq!(super::ts("2026-11-12T07:59:31.9+01:00"), Some(1794466800));
        assert_eq!(super::ts("2026-03-01T00:00:29-05:30"), Some(1772343000));
        assert_eq!(super::ts("2027-02-28T23:59:30+00:00"), Some(1803859200));
        assert_eq!(super::ts("2026-11-09T13:59:30.000001+00:00"), Some(1794232800));
    }

    #[test]
    fn encodings() {
        assert_eq!(super::b64url(b"\xfb\xff"), "-_8");
        assert_eq!(super::b64url(b"Man"), "TWFu");
        assert_eq!(super::b64url(b"Ma"), "TWE");
        assert_eq!(super::dec("4%2F0Ab%2b-x+y%"), "4/0Ab+-x y%");
        assert_eq!(super::enc("a b/é"), "a%20b%2F%C3%A9");
        assert_eq!(super::utc(1795532400), "2026-11-24T15:00:00Z");
        let v = super::sha256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk").unwrap();
        assert_eq!(super::b64url(&v), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"); // RFC 7636 appendix B
    }

    fn state(v: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn numbers_from_the_windows() {
        use serde_json::json;
        let t = 1_000_000.0;
        let base = json!({"t": 999_000, "last": {"five_hour": {"u": 40.0, "r": 1_010_000}, "seven_day": {"u": 36.0, "r": 1_500_000}}});
        // same period, higher: taken, and the reset time we already had is kept
        let mut st = state(base.clone());
        assert!(super::absorb(&mut st, &state(json!({"t": 999_900, "five_hour": {"u": 43.0, "r": 1_010_030}})), t));
        assert_eq!(st["last"]["five_hour"], json!({"u": 43.0, "r": 1_010_000}));
        assert_eq!(st["t"], json!(999_900));
        // an idle window with a lower number: only the time moves
        let mut st = state(base.clone());
        assert!(!super::absorb(&mut st, &state(json!({"t": 999_900, "five_hour": {"u": 12.0, "r": 1_010_000}})), t));
        assert_eq!(st["last"]["five_hour"]["u"], json!(40.0));
        // a new period starts lower: taken
        let mut st = state(base.clone());
        assert!(super::absorb(&mut st, &state(json!({"t": 999_900, "five_hour": {"u": 1.0, "r": 1_028_000}})), t));
        assert_eq!(st["last"]["five_hour"], json!({"u": 1.0, "r": 1_028_000}));
        // the week was reset early: the old 99 % of an idle window is ignored, a normal step is taken
        let reset = json!({"t": 999_900, "chute": {"seven_day": 1_500_000}, "last": {"five_hour": {"u": 40.0, "r": 1_010_000}, "seven_day": {"u": 14.0, "r": 1_500_000}}});
        let mut st = state(reset.clone());
        assert!(!super::absorb(&mut st, &state(json!({"t": 999_950, "seven_day": {"u": 99.0, "r": 1_500_000}})), t));
        assert_eq!((st["last"].clone(), st["t"].clone()), (reset["last"].clone(), json!(999_900)));
        assert!(super::absorb(&mut st, &state(json!({"t": 999_950, "seven_day": {"u": 15.0, "r": 1_500_000}})), t));
        assert_eq!(st["last"]["seven_day"]["u"], json!(15.0));
        // older than what the API gave, an earlier period, or a reset already passed: ignored
        let mut st = state(base.clone());
        assert!(!super::absorb(&mut st, &state(json!({"t": 998_000, "five_hour": {"u": 90.0, "r": 1_010_000}})), t));
        assert!(!super::absorb(&mut st, &state(json!({"t": 999_900, "five_hour": {"u": 90.0, "r": 1_001_000}, "seven_day": {"u": 99.0, "r": 999_999}})), t));
        assert_eq!(st["last"], base["last"]);
    }

    #[test]
    fn waits_grow() {
        use super::Fail;
        let net = Fail::Net(String::new());
        assert_eq!((net.wait(1), net.wait(2), net.wait(3), net.wait(9)), (20.0, 40.0, 80.0, 600.0));
        let rate = Fail::Rate(None);
        assert_eq!((rate.wait(1), rate.wait(2), rate.wait(5)), (300.0, 600.0, 3600.0));
        assert_eq!(Fail::Rate(Some(1200.0)).wait(1), 1200.0);
        assert_eq!(Fail::Token(String::new()).wait(1), 600.0);
    }

    #[test]
    fn pace_of_the_calls() {
        use serde_json::json;
        let mut st = state(json!({}));
        assert_eq!(super::fresh(&st, false), 300.0);
        assert_eq!(super::fresh(&st, true), 60.0);
        st.insert("calm".into(), json!(5));
        assert_eq!(super::fresh(&st, false), 900.0);
        st.remove("calm");
        super::learn(&mut st, true);
        super::learn(&mut st, true);
        assert_eq!((st["pace"].clone(), super::fresh(&st, false)), (json!(1200), 1200.0));
        super::learn(&mut st, true);
        assert_eq!(st["pace"], json!(1800));
        for _ in 0..24 {
            super::learn(&mut st, false);
        }
        assert_eq!((st["pace"].clone(), st["good"].clone()), (json!(1740), json!(0)));
        st.insert("pace".into(), json!(360));
        st.insert("good".into(), json!(23));
        super::learn(&mut st, false);
        assert!(st.get("pace").is_none() && st.get("good").is_none());
    }

    #[test]
    fn line_for_the_widget() {
        use serde_json::json;
        let t = 1_000_000.0;
        let last = json!({"five_hour": {"u": 40.4, "r": 1_010_000}, "seven_day": {"u": 36.0, "r": 999_000}});
        // failed after the last number: error shown, with the time left before the next try
        let st = state(json!({"t": 990_000, "tried": 999_990, "next": 1_000_290, "err": "trop de requêtes", "rl": true, "last": last}));
        let out = super::line(&st, t);
        assert_eq!((out["ok"].clone(), out["rl"].clone(), out["n"].clone()), (json!(false), json!(true), json!(290)));
        assert_eq!((out["s"].clone(), out["w"].clone(), out["wr"].clone()), (json!(40), json!(0), json!(0)));
        assert!(out["e"].as_str().unwrap().starts_with("trop de requêtes, nouvel essai à "));
        // a number came in since (from a window): no error any more
        let st = state(json!({"t": 999_995, "tried": 999_990, "next": 1_000_290, "err": "trop de requêtes", "rl": true, "last": last}));
        let out = super::line(&st, t);
        assert_eq!((out["ok"].clone(), out["e"].clone(), out["rl"].clone(), out["n"].clone()), (json!(true), json!(""), json!(false), json!(0)));
        assert_eq!(super::line(&state(json!({})), t)["s"], json!(-1));
    }
}
