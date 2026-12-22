// ASW Event: phones on the same Wi-Fi scan a QR code and submit Staff ID + name.
// The admin page (QR, list, prizes, lucky draw, Excel export) only answers on this computer.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::fs::{self, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Request, Response, Server};

mod pretest;

const PORT: u16 = 8090;
const PEOPLE: &str = "asw-event-data.txt"; // time, staff id, name, email (optional, newer files)
const PRIZES: &str = "asw-event-prizes.txt"; // prize, quantity, value, spins (in draw order)
const WINNERS: &str = "asw-event-winners.txt"; // time, prize, staff id
const SETTINGS: &str = "asw-event-settings.txt"; // key, value
const OLD_TITLE: &str = "asw-event-title.txt"; // title file from earlier versions
const TOKENS: &str = "asw-event-devices.txt"; // cookie token, staff id (phone that registered)
const IPS: &str = "asw-event-ips.txt"; // Wi-Fi address, staff id (one registration per phone)
const BG: &str = "asw-event-background.img"; // custom admin background image
const MUSIC: &str = "asw-event-music.audio"; // custom background music
                                             // Earlier rounds ("Quay tiếp"): same columns as the live files, prize names prefixed "R1 · ".
const HIST_PRIZES: &str = "asw-event-history-prizes.txt";
const HIST_WINNERS: &str = "asw-event-history-winners.txt";
const HIST_ABSENT: &str = "asw-event-history-absent.txt";
const HUB: &str = "asw-event-hub.img"; // custom image in the centre of the wheel
const ABSENT: &str = "asw-event-absent.txt"; // time, prize, staff id (skipped winners)

type Row = Vec<String>;

/// Each game has its own staff list, prizes, results and registered phones.
/// Game 1 keeps the plain file names (also those of earlier versions); game N uses "asw-event-gameN-…".
/// Requests are handled one at a time, so a plain global for the selected game is enough.
static GAME: AtomicU32 = AtomicU32::new(1);
const GAME_FILES: [&str; 8] = [
    PEOPLE,
    PRIZES,
    WINNERS,
    ABSENT,
    HIST_PRIZES,
    HIST_WINNERS,
    HIST_ABSENT,
    TOKENS,
];
const GAME_KEYS: [&str; 4] = ["round", "closed", "close_at", "remote"];

const MAX_GAMES: u32 = 9;

/// Selects a game until the end of the scope, then goes back to the previous one.
struct InGame(u32);
fn in_game(g: u32) -> InGame {
    InGame(GAME.swap(g.clamp(1, MAX_GAMES), Ordering::Relaxed))
}
impl Drop for InGame {
    fn drop(&mut self) {
        GAME.store(self.0, Ordering::Relaxed);
    }
}

/// How many games there are (2 unless more were added by hand or by an import).
fn games() -> u32 {
    setting("games").parse().unwrap_or(2).clamp(2, MAX_GAMES)
}

fn game() -> u32 {
    GAME.load(Ordering::Relaxed)
}

/// Actual name of a data file (or of its dated backup) in game `g`.
fn game_file(file: &str, g: u32) -> String {
    let own = file.starts_with(IPS) || GAME_FILES.iter().any(|f| file.starts_with(f));
    if g > 1 && own {
        file.replacen("asw-event-", &format!("asw-event-game{g}-"), 1)
    } else {
        file.to_string()
    }
}

fn game_key(key: &str, g: u32) -> String {
    if g > 1 && GAME_KEYS.contains(&key) {
        format!("game{g}.{key}")
    } else {
        key.to_string()
    }
}

/// Folder next to the exe that holds every data file, so only the exe shows beside it.
const DATA_DIR: &str = "asw-event-data";

fn exe_dir() -> PathBuf {
    if let Some(dir) = pretest::DIR.get() {
        return dir.clone(); // the test copy never sees the real data
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_default()
}

fn path(file: &str) -> PathBuf {
    path_in(&exe_dir(), &game_file(file, game()))
}

fn path_in(dir: &Path, name: &str) -> PathBuf {
    let (data, beside) = (dir.join(DATA_DIR), dir.join(name));
    let _ = fs::create_dir_all(&data);
    let inside = data.join(name);
    // A file that `tidy` could not move (locked by a sync tool, say) keeps working where it is.
    if !data.is_dir() || (!inside.exists() && beside.exists()) {
        beside
    } else {
        inside
    }
}

/// Earlier versions kept the data files loose beside the exe: move them into the data folder.
/// A file already in the folder wins; the loose one is kept next to it under a dated name.
fn tidy(dir: &Path) {
    let data = dir.join(DATA_DIR);
    let _ = fs::create_dir_all(&data);
    let shared = [SETTINGS, OLD_TITLE, IPS, BG, MUSIC, HUB];
    let known: Vec<String> = (1..=MAX_GAMES)
        .flat_map(|g| {
            GAME_FILES
                .iter()
                .chain(&shared)
                .map(move |f| game_file(f, g))
        })
        .collect();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        let ours = known.iter().any(|k| {
            name.strip_prefix(k.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        });
        if !ours || !e.path().is_file() {
            continue;
        }
        let mut to = data.join(&name);
        if to.exists() {
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
            to = data.join(format!("{name}.{stamp}.loose"));
        }
        for _ in 0..5 {
            if fs::rename(e.path(), &to).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Tab-separated lines; fields are `clean`ed so they hold no tabs or newlines.
fn read(file: &str, cols: usize) -> Vec<Row> {
    fs::read_to_string(path(file))
        .unwrap_or_default()
        .lines()
        .map(|l| l.splitn(cols, '\t').map(str::to_string).collect::<Row>())
        .filter(|r| r.len() == cols)
        .collect()
}

/// Prizes in draw order; older files have no spins column, so it defaults to 1.
fn prizes() -> Vec<Row> {
    prizes_in(PRIZES)
}
fn prizes_in(file: &str) -> Vec<Row> {
    let mut v = read(file, 3);
    for p in &mut v {
        // Older files lack the later columns: spins defaults to 1, suspense to off.
        let mut rest = p[2].split('\t').map(str::to_string);
        let value = rest.next().unwrap_or_default();
        let spins = rest.next().unwrap_or_else(|| "1".into());
        let suspense = rest.next().unwrap_or_default();
        p[2] = value;
        p.push(spins);
        p.push(suspense);
    }
    v
}

fn write_all(file: &str, rows: &[Row]) -> std::io::Result<()> {
    let text: String = rows.iter().map(|r| r.join("\t") + "\n").collect();
    fs::write(path(file), text)
}

fn append(file: &str, fields: &[&str]) -> std::io::Result<()> {
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path(file))?;
    writeln!(f, "{}", fields.join("\t"))
}

fn setting(key: &str) -> String {
    let key = game_key(key, game());
    read(SETTINGS, 2)
        .into_iter()
        .find(|r| r[0] == key)
        .map(|r| r[1].clone())
        .unwrap_or_default()
}

fn set(pairs: &[(&str, &str)]) -> std::io::Result<()> {
    let mut rows = read(SETTINGS, 2);
    for (k, v) in pairs {
        let k = game_key(k, game());
        rows.retain(|r| r[0] != k);
        // Callers clean their values; only keep each record on one line here.
        rows.push(vec![k, v.replace(['\t', '\n', '\r'], " ")]);
    }
    write_all(SETTINGS, &rows)
}

/// Test staff use Staff IDs ASWVN99001..ASWVN99050.
fn is_test(id: &str) -> bool {
    id.strip_prefix("ASWVN99")
        .and_then(|n| n.parse::<u32>().ok())
        .is_some_and(|n| (1..=50).contains(&n))
}

fn add_test_staff() -> std::io::Result<()> {
    const LAST: [&str; 10] = [
        "Nguyễn", "Trần", "Lê", "Phạm", "Hoàng", "Võ", "Đặng", "Bùi", "Đỗ", "Ngô",
    ];
    const MID: [&str; 5] = ["Văn", "Thị", "Minh", "Ngọc", "Quốc"];
    const FIRST: [&str; 10] = [
        "An", "Bình", "Cường", "Dung", "Hà", "Huy", "Lan", "Khánh", "Mai", "Nam",
    ];
    let have = people();
    for i in 1..=50usize {
        let id = format!("ASWVN{}", 99000 + i);
        if !have.iter().any(|r| r[1] == id) {
            let name = format!("{} {} {}", LAST[i % 10], MID[i % 5], FIRST[(i * 7) % 10]);
            append(PEOPLE, &[&now(), &id, &name])?;
        }
    }
    // Test prizes, marked with TEST_PRIZE so "Remove test staff" can take them out again.
    let have = prizes();
    for (name, qty, value) in [
        ("Giải Ba", "3", "Voucher Got It 200k"),
        ("Giải Nhì", "2", "Vé xem phim Xmax"),
        ("Giải Nhất", "1", "Voucher Spa 1tr"),
    ] {
        let name = format!("{TEST_PRIZE}{name}");
        if !have.iter().any(|p| p[0] == name) {
            append(PRIZES, &[&name, qty, value, "1", ""])?;
        }
    }
    Ok(())
}

/// Drops test staff and any draw results that point at them.
fn round() -> u32 {
    setting("round").parse().unwrap_or(1).max(1)
}

/// "Quay tiếp": move this round's prizes, winners and absences into the history (prefixed
/// "R<n> · ") and start an empty round. Registrations stay; earlier winners may win again.
fn next_round() -> std::io::Result<()> {
    let tag = |s: &str| format!("R{} · {s}", round());
    for mut p in prizes() {
        p[0] = tag(&p[0]);
        append(
            HIST_PRIZES,
            &p.iter().map(String::as_str).collect::<Vec<_>>(),
        )?;
    }
    for (live, hist) in [(WINNERS, HIST_WINNERS), (ABSENT, HIST_ABSENT)] {
        for w in read(live, 3) {
            append(hist, &[&w[0], &tag(&w[1]), &w[2]])?;
        }
        let _ = fs::remove_file(path(live));
    }
    write_all(PRIZES, &[])?;
    set(&[("round", &(round() + 1).to_string())])
}

/// Remove a mistyped registration (and its phone's login) so the person can register again.
fn delete_person(id: &str) -> std::io::Result<()> {
    for (file, col) in [(PEOPLE, 1), (ABSENT, 2), (TOKENS, 1), (IPS, 1)] {
        let cols = if file == TOKENS || file == IPS { 2 } else { 3 };
        let rows: Vec<Row> = read(file, cols)
            .into_iter()
            .filter(|r| r[col] != id)
            .collect();
        write_all(file, &rows)?;
    }
    Ok(())
}

/// Fix a mistyped name or Staff ID; a new ID is carried into winners, absences and the phone login.
fn edit_person(old: &str, new: &str, name: &str) -> std::io::Result<()> {
    let mut rows = read(PEOPLE, 3);
    for r in rows.iter_mut().filter(|r| r[1] == old) {
        // Keep the optional email column that rides after the name.
        let email = r[2].split_once('\t').map(|(_, e)| e.to_string());
        r[1] = new.into();
        r[2] = email.map_or(name.into(), |e| format!("{name}\t{e}"));
    }
    write_all(PEOPLE, &rows)?;
    // Earlier rounds too: otherwise a past winner with a corrected ID could win again.
    for (file, cols, col) in [
        (WINNERS, 3, 2),
        (ABSENT, 3, 2),
        (HIST_WINNERS, 3, 2),
        (HIST_ABSENT, 3, 2),
        (TOKENS, 2, 1),
        (IPS, 2, 1),
    ] {
        let mut rows = read(file, cols);
        rows.iter_mut()
            .filter(|r| r[col] == old)
            .for_each(|r| r[col] = new.into());
        write_all(file, &rows)?;
    }
    Ok(())
}

const TEST_PRIZE: &str = "🧪 ";

fn remove_test_staff() -> std::io::Result<()> {
    for (file, col) in [(PEOPLE, 1), (WINNERS, 2), (ABSENT, 2)] {
        let rows: Vec<Row> = read(file, 3)
            .into_iter()
            .filter(|r| !is_test(&r[col]) && !(file != PEOPLE && r[1].starts_with(TEST_PRIZE)))
            .collect();
        write_all(file, &rows)?;
    }
    let rows: Vec<Row> = read(PRIZES, 3)
        .into_iter()
        .filter(|p| !p[0].starts_with(TEST_PRIZE))
        .collect();
    write_all(PRIZES, &rows)
}

/// "Reset list" backups of this game's staff list, oldest first.
fn people_backups() -> Vec<String> {
    let prefix = format!("{}.", game_file(PEOPLE, game()));
    let dir = path(PEOPLE)
        .parent()
        .map(|d| d.to_path_buf())
        .unwrap_or_default();
    let mut v: Vec<String> = fs::read_dir(dir)
        .map(|d| {
            d.filter_map(|e| e.ok()?.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    v.retain(|n| n.starts_with(&prefix) && n.ends_with(".bak"));
    v.sort();
    v
}

/// Newest "Reset list" backup of the staff list, if any (its file name after the data folder).
fn last_reset() -> Option<String> {
    people_backups().pop()
}

/// Undo the last "Reset list": bring the old list back, keeping anyone who registered since.
fn undo_reset() -> std::io::Result<()> {
    let Some(bak) = last_reset() else {
        return Ok(());
    };
    let stamp = &bak[game_file(PEOPLE, game()).len()..];
    for (file, cols, key) in [(PEOPLE, 3, 1), (TOKENS, 2, 0), (IPS, 2, 0)] {
        let old_name = format!("{file}{stamp}");
        let mut rows = read(&old_name, cols);
        for r in read(file, cols) {
            if !rows.iter().any(|o| o[key] == r[key]) {
                rows.push(r);
            }
        }
        write_all(file, &rows)?;
        let _ = fs::rename(path(&old_name), path(&format!("{old_name}.undone")));
    }
    Ok(())
}

/// Rows to add for an imported list ("staff id<TAB>name" per line): bad IDs and anyone already
/// registered (or repeated in the list) are left out; a missing name becomes the ID.
fn import_rows(text: &str, have: &[Row], time: &str) -> Vec<Row> {
    let mut seen: std::collections::HashSet<String> = have.iter().map(|r| r[1].clone()).collect();
    text.lines()
        .filter_map(|l| {
            let (id, name) = l.split_once('\t').unwrap_or((l, ""));
            let (id, name) = (staff_id(id)?, clean(name));
            let name = if name.is_empty() { id.clone() } else { name };
            seen.insert(id.clone())
                .then(|| vec![time.to_string(), id, name, String::new()])
        })
        .collect()
}

fn epoch() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Open unless closed by hand or the countdown has run out.
fn reg_open() -> bool {
    let close_at = setting("close_at").parse::<u64>().unwrap_or(0);
    setting("closed") != "1" && (close_at == 0 || epoch() < close_at)
}

/// Staff ID of the phone that registered, from its cookie.
fn device(req: &Request) -> Option<String> {
    let cookie = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Cookie"))?
        .value
        .as_str()
        .to_string();
    let token = cookie
        .split(';')
        .find_map(|c| c.trim().strip_prefix("asw="))?
        .to_string();
    read(TOKENS, 2)
        .into_iter()
        .find(|r| r[0] == token)
        .map(|r| r[1].clone())
}

/// The latest winner may start the next draw from their phone, once, when the organiser allows it.
fn can_spin(id: &str) -> bool {
    !wheel_turning()
        && setting("winner_spin") == "on"
        && setting("remote").is_empty()
        && read(WINNERS, 3).last().is_some_and(|w| w[2] == id)
        && next_prize(&prizes(), &read(WINNERS, 3)).is_some()
}

fn json(s: String) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(s).with_header(hdr("Content-Type", "application/json; charset=utf-8"))
}

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn main() {
    if pretest::is_test_copy() {
        return;
    }
    let admin = format!("http://127.0.0.1:{PORT}/admin");
    let server = match Server::http(("0.0.0.0", PORT)) {
        Ok(s) => s,
        // Port busy: usually an older copy still running in the background, which would make
        // the browser show the old version. Stop it and take the port over.
        Err(_) => match take_over_port() {
            Some(s) => s,
            None => return open(&admin),
        },
    };
    scan_networks(false); // the QR code needs the address right away
    std::thread::spawn(|| {
        let mut round = 0u32;
        loop {
            scan_networks(round.is_multiple_of(3));
            round = round.wrapping_add(1);
            std::thread::sleep(Duration::from_secs(4));
        }
    });
    tidy(&exe_dir()); // only now: an older copy still running would write its files back
    GAME.store(
        setting("game").parse().unwrap_or(1).clamp(1, games()),
        Ordering::Relaxed,
    );
    // First run: 50 test staff so the draw can be tried at once (removed in Settings).
    if game() == 1 && !path(PEOPLE).exists() {
        let _ = add_test_staff();
    }
    // First run: sample prizes to test with (edit or delete in the Prizes table).
    if game() == 1 && !path(PRIZES).exists() {
        for p in [
            // Draw order: smallest prize first, the top prize last.
            ["Third Prize", "3", "AirPods Pro 3", "1"],
            ["Second Prize", "2", "iPad mini", "1"],
            ["First Prize", "1", "iPhone 18 Fold", "1"],
        ] {
            let _ = append(PRIZES, &p);
        }
    }
    open(&admin);
    // Requests run one at a time in this loop, so quitting here never cuts off a file write.
    let mut tabs = Tabs::default();
    loop {
        match server.recv_timeout(Duration::from_secs(1)) {
            Ok(Some(req)) => {
                tabs.note(&req, Instant::now());
                let _ = handle(req);
            }
            Ok(None) => {}
            Err(_) => return,
        }
        tabs.check(Instant::now(), alive);
        if tabs.quit_at.is_some_and(|t| Instant::now() >= t) {
            return;
        }
    }
}

/// An organiser page open in the browser.
struct Tab {
    id: String,
    last: Instant,       // last poll
    pid: Option<String>, // the browser process that polls
}

/// When the last organiser page is closed the app quits by itself. That takes either the page's own
/// goodbye or the end of its browser process (a browser that exits sends no goodbye). Silence alone
/// never stops the app: the page may be minimised or the computer asleep.
#[derive(Default)]
struct Tabs {
    open: Vec<Tab>,
    closed: String, // a poll still in flight when its page closed must not count
    checked: Option<Instant>,
    quit_at: Option<Instant>,
}

impl Tabs {
    const GRACE: Duration = Duration::from_secs(8); // a reload is back well within this
    const SILENT: Duration = Duration::from_secs(8); // pages poll every 3 s

    fn note(&mut self, req: &Request, now: Instant) {
        let Some(from) = req.remote_addr().filter(|a| a.ip().is_loopback()) else {
            return;
        };
        if let Some(id) = req.url().strip_prefix("/state?tab=") {
            self.seen(id, now, || browser_pid(from.port()));
        } else if let Some(id) = req.url().strip_prefix("/bye?tab=") {
            self.bye(id, now);
        }
    }

    fn seen(&mut self, id: &str, now: Instant, pid: impl Fn() -> Option<String>) {
        if id == self.closed {
            return;
        }
        match self.open.iter_mut().find(|t| t.id == id) {
            Some(t) => t.last = now,
            None => self.open.push(Tab {
                id: id.to_string(),
                last: now,
                pid: pid(),
            }),
        }
        self.quit_at = None;
    }

    fn bye(&mut self, id: &str, now: Instant) {
        self.closed = id.to_string();
        self.open.retain(|t| t.id != id);
        if self.open.is_empty() {
            self.quit_at = Some(now + Self::GRACE);
        }
    }

    /// Forget silent pages whose browser is gone; quit if none is left.
    fn check(&mut self, now: Instant, alive: impl Fn(&str) -> bool) {
        let had = !self.open.is_empty();
        let silent = |t: &Tab| now.duration_since(t.last) >= Self::SILENT;
        if !self.open.iter().any(silent)
            || self
                .checked
                .is_some_and(|c| now.duration_since(c) < Self::SILENT)
        {
            return;
        }
        self.checked = Some(now);
        self.open
            .retain(|t| !silent(t) || t.pid.as_deref().is_none_or(&alive));
        if had && self.open.is_empty() && self.quit_at.is_none() {
            self.quit_at = Some(now);
        }
    }
}

/// Run a Windows command without flashing a console window; its output, if it worked.
#[cfg(windows)]
fn run_hidden(cmd: &str, args: &[&str]) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new(cmd)
        .args(args)
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    let ok = out.status.success();
    ok.then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}
#[cfg(not(windows))]
fn run_hidden(_: &str, _: &[&str]) -> Option<String> {
    None
}

/// The process on this computer that connected to us from `port`.
fn browser_pid(port: u16) -> Option<String> {
    pid_of(&run_hidden("netstat", &["-ano", "-p", "TCP"])?, port)
}

fn pid_of(netstat: &str, port: u16) -> Option<String> {
    let (from, to) = (format!("127.0.0.1:{port}"), format!("127.0.0.1:{PORT}"));
    netstat.lines().find_map(|l| {
        let c: Vec<&str> = l.split_whitespace().collect();
        (c.len() == 5 && c[1] == from && c[2] == to && c[4] != "0").then(|| c[4].to_string())
    })
}

/// If this cannot be found out, assume the process is still running.
fn alive(pid: &str) -> bool {
    let filter = format!("PID eq {pid}");
    run_hidden("tasklist", &["/FI", &filter, "/FO", "CSV", "/NH"])
        .is_none_or(|out| out.contains(&format!("\"{pid}\"")))
}

/// Stop whatever process is listening on PORT (found with netstat, so a renamed copy such as
/// "asw-event (1).exe" is caught too), then bind again for up to 5 s.
fn take_over_port() -> Option<Server> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new("netstat")
            .args(["-ano", "-p", "TCP"])
            .creation_flags(NO_WINDOW)
            .output()
            .ok()?;
        let me = std::process::id().to_string();
        for pid in listening_pids(&String::from_utf8_lossy(&out.stdout), PORT) {
            if pid != me {
                let _ = std::process::Command::new("taskkill")
                    .args(["/PID", &pid, "/F"])
                    .creation_flags(NO_WINDOW)
                    .status();
            }
        }
        for _ in 0..25 {
            if let Ok(s) = Server::http(("0.0.0.0", PORT)) {
                return Some(s);
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
    None
}

/// PIDs in `netstat -ano` output that listen on the given TCP port.
#[cfg_attr(not(windows), allow(dead_code))]
fn listening_pids(netstat: &str, port: u16) -> Vec<String> {
    let suffix = format!(":{port}");
    let mut v: Vec<String> = netstat
        .lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.split_whitespace().collect();
            // The state word may be translated, so a 0-port foreign address also means listening.
            (c.len() == 5
                && c[0] == "TCP"
                && c[1].ends_with(&suffix)
                && (c[3] == "LISTENING" || c[2].ends_with(":0")))
            .then(|| c[4].to_string())
        })
        .collect();
    v.dedup();
    v
}

fn open(url: &str) {
    #[cfg(windows)]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    #[cfg(not(windows))]
    println!("{url}");
}

/// Who sent a request. Only in the pre-event test copy may a header stand in for a phone's address.
fn peer(req: &Request) -> Option<IpAddr> {
    if pretest::DIR.get().is_some() {
        if let Some(h) = req.headers().iter().find(|h| h.field.equiv("X-Phone")) {
            return h.value.as_str().parse().ok();
        }
    }
    req.remote_addr().map(|a| a.ip())
}

fn handle(mut req: Request) -> std::io::Result<()> {
    let local = peer(&req).is_some_and(|ip| ip.is_loopback());
    let url = req.url().split('?').next().unwrap_or("").to_string();
    // Uploads (raw bytes; an empty body removes the file) and their downloads.
    let file = match url.as_str() {
        "/background" | "/bg" => Some((BG, 500 << 20)),
        "/music-upload" | "/music" => Some((MUSIC, 500 << 20)),
        "/hub-upload" | "/hub" => Some((HUB, 5 << 20)),
        _ => None,
    };
    if let (Some((file, max)), true) = (file, local) {
        if *req.method() == Method::Post {
            let mut data = Vec::new();
            req.as_reader().take(max).read_to_end(&mut data)?;
            if file == BG {
                set(&[("bg_video", if is_video(&data) { "on" } else { "" })])?;
            }
            if data.is_empty() {
                let _ = fs::remove_file(path(file));
            } else {
                fs::write(path(file), data)?;
            }
            return req.respond(Response::empty(204));
        }
        // On its own thread: once a browser has buffered enough video it stops reading, and
        // waiting for it here would freeze the whole app (registration included).
        let file = path(file);
        std::thread::spawn(move || send_file(req, file));
        return Ok(());
    }
    let mut body = String::new();
    if *req.method() == Method::Post {
        // An imported staff list is larger than any form.
        let max = if local && url == "/people/import" {
            4 << 20
        } else {
            64 << 10
        };
        req.as_reader().take(max).read_to_string(&mut body)?;
    }
    let f = |k| field(&body, k).map(|v| clean(&v)).unwrap_or_default();
    let me = device(&req);
    // An import fills the prizes of every game, not only the selected one.
    let _in = match f("game").parse() {
        Ok(g) if local && matches!(url.as_str(), "/prize" | "/prize/delete") => Some(in_game(g)),
        _ => None,
    };
    match (req.method(), url.as_str()) {
        (Method::Get, "/") => {
            note_phone(&req);
            req.respond(html(PHONE))
        }
        (Method::Get, "/me") => {
            note_phone(&req);
            req.respond(json(phone_json(me.as_deref())))
        }
        (Method::Post, "/submit") => {
            let id = staff_id(&f("id")).unwrap_or_default();
            // Only the Staff ID is required; without a name the ID stands in (editable later by the organiser).
            let name = match f("name") {
                n if n.is_empty() => known_name(&id).unwrap_or_else(|| id.clone()),
                n => n,
            };
            let ask_email = false /* working email option removed */;
            if setting("ask_name") == "on" && f("name").trim().chars().count() < 2 {
                return req.respond(json(
                    "{\"ok\":false,\"msg\":\"Please enter your full name.\"}".into(),
                ));
            }
            let email = if ask_email { f("email") } else { String::new() };
            let fail = |m: &str| json(format!("{{\"ok\":false,\"msg\":{}}}", js(m)));
            if !reg_open() {
                return req.respond(fail("Registration is closed."));
            }
            if id.is_empty() {
                return req.respond(fail(
                    "Please enter your Staff ID number (at least 3 digits, e.g. 083).",
                ));
            }
            if ask_email && !valid_email(&email) {
                return req.respond(fail(
                    "Please enter a valid working email (e.g. name@company.com).",
                ));
            }
            if people().iter().any(|r| r[1] == id) {
                return req.respond(fail(&format!(
                    "Staff ID {id} is already registered. No need to submit again."
                )));
            }
            // One phone registers one Staff ID: by its cookie and by its Wi-Fi address (which a
            // private tab or another browser does not change). The organiser's own PC is exempt,
            // and turning this off lets someone register a colleague whose phone broke.
            let ip = peer(&req)
                .filter(|a| !a.is_loopback())
                .map(|a| a.to_string());
            if setting("one_device") != "off" {
                let reg = people();
                let known = |pid: &str| reg.iter().any(|r| r[1] == pid);
                let by_ip = ip.as_ref().and_then(|ip| {
                    read(IPS, 2)
                        .into_iter()
                        .find(|r| &r[0] == ip && known(&r[1]))
                });
                if let Some(prev) = me
                    .clone()
                    .filter(|m| known(m))
                    .or(by_ip.map(|r| r[1].clone()))
                {
                    return req.respond(fail(&format!(
                        "This phone has already registered Staff ID {prev}. Each phone can register only one Staff ID – please ask the organisers if you need help."
                    )));
                }
            }
            append(PEOPLE, &[&now(), &id, &name, &email])?;
            if let Some(ip) = &ip {
                append(IPS, &[ip, &id])?;
            }
            let token = format!("{:016x}{:016x}", random(), random().rotate_left(17));
            append(TOKENS, &[&token, &id])?;
            req.respond(json("{\"ok\":true}".into()).with_header(hdr(
                "Set-Cookie",
                &format!("asw={token}; Max-Age=172800; Path=/; SameSite=Lax"),
            )))
        }
        (Method::Post, "/phone-spin") => match me {
            Some(id) if can_spin(&id) => {
                set(&[("remote", &id)])?;
                req.respond(json("{\"ok\":true}".into()))
            }
            _ => req.respond(Response::from_string("Not allowed").with_status_code(403)),
        },
        (Method::Post, "/registration") if local => {
            let minutes = f("minutes").parse::<u64>().unwrap_or(0).min(24 * 60);
            let close_at = (epoch() + minutes * 60).to_string();
            match f("action").as_str() {
                "close" => set(&[("closed", "1"), ("close_at", "")])?,
                "timer" if minutes > 0 => set(&[("closed", "0"), ("close_at", &close_at)])?,
                _ => set(&[("closed", "0"), ("close_at", "")])?,
            }
            req.respond(Response::empty(204))
        }
        (Method::Get, "/wifi.svg") if local => {
            let svg = qrcode::QrCode::new(wifi_qr(&setting("ssid"), &setting("pass")))
                .map(|c| {
                    c.render::<qrcode::render::svg::Color>()
                        .min_dimensions(200, 200)
                        .build()
                })
                .unwrap_or_default();
            req.respond(
                Response::from_string(svg)
                    .with_header(hdr("Content-Type", "image/svg+xml"))
                    .with_header(hdr("Cache-Control", "no-cache")),
            )
        }
        (Method::Get, "/applause.mp3") if local => {
            std::thread::spawn(move || send_bytes(req, APPLAUSE)); // see send_file
            Ok(())
        }
        (Method::Get, "/admin") if local => req.respond(html(&admin_page())),
        (Method::Get, "/state") if local => req.respond(json(state_json())),
        (Method::Get, "/reg.svg") if local => {
            let url = reg_url(&net());
            req.respond(html(&reg_qr(&url)))
        }
        (Method::Post, "/net") if local => {
            set(&[("net", &f("net"))])?;
            req.respond(Response::empty(204))
        }
        (Method::Get, "/pretest") if local => req.respond(json(pretest::json_text())),
        (Method::Post, "/pretest") if local => {
            pretest::start();
            req.respond(json(pretest::json_text()))
        }
        // The page adds what only people can judge (sound, screen) and reports the outcome.
        (Method::Post, "/pretest/done") if local => {
            set(&[("pretest", &format!("{}|{}", now(), f("result")))])?;
            req.respond(Response::empty(204))
        }
        (Method::Post, "/settings") if local => {
            // Another Wi-Fi: what phones proved about the old one no longer counts.
            if f("ssid") != setting("ssid") || f("pass") != setting("pass") {
                net().phones.clear();
            }
            set(&[
                ("title", &f("title")),
                ("ssid", &f("ssid")),
                ("pass", &f("pass")),
                ("winner_spin", &f("winner_spin")),
                ("mascot", &f("mascot")),
                ("ask_name", &f("ask_name")),
                ("one_device", &f("one_device")),
                ("chars", &f("chars")),
                ("theme", &f("theme")),
                ("yt", &f("yt")),
                ("absent_secs", &f("absent_secs")),
                ("cont_mins", &f("cont_mins")),
                (
                    "win_phrases",
                    &phrases(&field(&body, "win_phrases").unwrap_or_default()),
                ),
                (
                    "cont_phrases",
                    &phrases(&field(&body, "cont_phrases").unwrap_or_default()),
                ),
                (
                    "phrases",
                    &phrases(&field(&body, "phrases").unwrap_or_default()),
                ),
            ])?;
            req.respond(Response::empty(204))
        }
        (Method::Post, "/person/delete") if local => {
            let id = f("id");
            if read(WINNERS, 3)
                .iter()
                .chain(&read(HIST_WINNERS, 3))
                .any(|w| w[2] == id)
            {
                return req.respond(
                    Response::from_string(format!(
                        "{id} has already won a prize and cannot be deleted."
                    ))
                    .with_status_code(409),
                );
            }
            delete_person(&id)?;
            req.respond(Response::empty(204))
        }
        (Method::Post, "/person/edit") if local => {
            let (old, name) = (f("old"), f("name"));
            let Some(new) = staff_id(&f("id")) else {
                return req.respond(
                    Response::from_string("Staff ID must be 3–10 digits, e.g. 083.")
                        .with_status_code(400),
                );
            };
            if name.is_empty() {
                return req.respond(
                    Response::from_string("Full name is required.").with_status_code(400),
                );
            }
            if new != old && people().iter().any(|r| r[1] == new) {
                return req.respond(
                    Response::from_string(format!("{new} is already registered by someone else."))
                        .with_status_code(409),
                );
            }
            edit_person(&old, &new, &name)?;
            req.respond(Response::empty(204))
        }
        (Method::Post, "/test-staff") if local => {
            if f("action") == "remove" {
                remove_test_staff()?;
            } else {
                add_test_staff()?;
            }
            req.respond(Response::empty(204))
        }
        (Method::Post, "/reset") if local => {
            // Keep a dated copy of the draw results instead of deleting them.
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
            for file in [WINNERS, ABSENT, HIST_PRIZES, HIST_WINNERS, HIST_ABSENT] {
                let _ = fs::rename(path(file), path(&format!("{file}.{stamp}.bak")));
            }
            set(&[("round", "1")])?;
            req.respond(Response::empty(204))
        }
        (Method::Post, "/people/reset") if local => {
            // Clear the staff list (a dated backup is kept) and reopen registration; prizes and results stay.
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
            for file in [PEOPLE, TOKENS, IPS] {
                let _ = fs::rename(path(file), path(&format!("{file}.{stamp}.bak")));
            }
            set(&[("closed", "0"), ("close_at", "")])?;
            req.respond(Response::empty(204))
        }
        (Method::Post, "/people/import") if local => {
            let rows = import_rows(&body, &people(), &now());
            for r in &rows {
                append(PEOPLE, &r.iter().map(String::as_str).collect::<Vec<_>>())?;
            }
            req.respond(json(format!("{{\"added\":{}}}", rows.len())))
        }
        (Method::Post, "/people/undo") if local => {
            undo_reset()?;
            req.respond(Response::empty(204))
        }
        (Method::Post, "/bye") if local => req.respond(Response::empty(204)), // see Tabs
        (Method::Post, "/music-to-bg") if local => {
            // The video uploaded for its sound becomes the background too (no second upload).
            if !music_is_video() {
                return req.respond(
                    Response::from_string("The uploaded music is not a video.")
                        .with_status_code(400),
                );
            }
            fs::copy(path(MUSIC), path(BG))?;
            set(&[("bg_video", "on")])?;
            req.respond(Response::empty(204))
        }
        (Method::Post, "/game") if local => {
            let g = f("game").parse().unwrap_or(1).clamp(1, MAX_GAMES);
            set(&[
                ("game", &g.to_string()),
                ("games", &games().max(g).to_string()),
            ])?;
            GAME.store(g, Ordering::Relaxed);
            req.respond(Response::empty(204))
        }
        (Method::Post, "/round/next") if local => {
            next_round()?;
            req.respond(Response::empty(204))
        }
        (Method::Post, "/prize") if local => {
            let (name, value) = (f("name"), f("value"));
            let qty = f("qty").parse::<u32>().unwrap_or(0);
            let spins = f("spins").parse::<u32>().unwrap_or(1).clamp(1, 5);
            let suspense = if f("suspense").is_empty() { "" } else { "on" };
            if game() > games() {
                set(&[("games", &game().to_string())])?;
            }
            if !name.is_empty() && qty > 0 && !prizes().iter().any(|p| p[0] == name) {
                append(
                    PRIZES,
                    &[
                        &name,
                        &qty.to_string(),
                        &value,
                        &spins.to_string(),
                        suspense,
                    ],
                )?;
            }
            req.respond(Response::empty(204))
        }
        (Method::Post, "/prize/move") if local => {
            let mut all = prizes();
            if let Some(i) = all.iter().position(|p| p[0] == f("name")) {
                let j = if f("dir") == "up" {
                    i.checked_sub(1)
                } else {
                    Some(i + 1)
                };
                if let Some(j) = j.filter(|j| *j < all.len()) {
                    all.swap(i, j);
                    write_all(PRIZES, &all)?;
                }
            }
            req.respond(Response::empty(204))
        }
        (Method::Post, "/prize/moveto") if local => {
            // Drag and drop: move a prize to a new position in the draw order.
            let mut all = prizes();
            if let Some(i) = all.iter().position(|p| p[0] == f("name")) {
                let to = f("to").parse::<usize>().unwrap_or(i).min(all.len() - 1);
                let p = all.remove(i);
                all.insert(to, p);
                write_all(PRIZES, &all)?;
            }
            req.respond(Response::empty(204))
        }
        (Method::Post, "/prize/suspense") if local => {
            let mut all = prizes();
            if let Some(p) = all.iter_mut().find(|p| p[0] == f("name")) {
                p[4] = if p[4] == "on" {
                    String::new()
                } else {
                    "on".into()
                };
                write_all(PRIZES, &all)?;
            }
            req.respond(Response::empty(204))
        }
        (Method::Post, "/prize/spins") if local => {
            // dir = +1 / -1: change how many times the wheel spins for this prize (1–5).
            let mut all = prizes();
            if let Some(p) = all.iter_mut().find(|p| p[0] == f("name")) {
                let n = p[3].parse::<i32>().unwrap_or(1) + f("dir").parse::<i32>().unwrap_or(0);
                p[3] = n.clamp(1, 5).to_string();
                write_all(PRIZES, &all)?;
            }
            req.respond(Response::empty(204))
        }
        (Method::Post, "/prize/delete") if local => {
            // Its winners and absences go with it, so results never point at a missing prize.
            let name = f("name");
            let all: Vec<Row> = prizes().into_iter().filter(|p| p[0] != name).collect();
            write_all(PRIZES, &all)?;
            for file in [WINNERS, ABSENT] {
                let rows: Vec<Row> = read(file, 3).into_iter().filter(|w| w[1] != name).collect();
                write_all(file, &rows)?;
            }
            req.respond(Response::empty(204))
        }
        (Method::Post, "/draw") if local => {
            set(&[("remote", "")])?; // a phone's spin request is used up by this draw
            let winners = read(WINNERS, 3);
            let prizes = prizes();
            // Empty prize = the next one in the organiser's order.
            let prize = match f("prize") {
                p if !p.is_empty() => p,
                _ => next_prize(&prizes, &winners).unwrap_or_default(),
            };
            let absent = read(ABSENT, 3);
            // Earlier rounds' winners may win again unless the organiser turned that off.
            // Each person wins once; to win again they must register again after "Reset list".
            let past = read(HIST_WINNERS, 3);
            let present: Vec<Row> = people()
                .into_iter()
                .filter(|r| {
                    !absent.iter().any(|a| a[2] == r[1]) && !past.iter().any(|w| won_since(w, r))
                })
                .collect();
            match pick(&present, &prizes, &winners, &prize, random()) {
                Ok(p) => {
                    append(WINNERS, &[&now(), &prize, &p[1]])?;
                    HOLD.store(epoch() + HOLD_MAX, Ordering::Relaxed);
                    req.respond(Response::from_string(format!(
                        "{prize}\t{}\t{}",
                        p[1], p[2]
                    )))
                }
                Err(e) => req.respond(Response::from_string(e).with_status_code(400)),
            }
        }
        (Method::Post, "/shown") if local => {
            HOLD.store(0, Ordering::Relaxed);
            req.respond(Response::empty(204))
        }
        (Method::Post, "/skip" | "/undo") if local => {
            HOLD.store(0, Ordering::Relaxed);
            // Undo the win. /skip: winner not present, keep them out of later draws.
            // /undo: it was only a test spin, nothing is recorded.
            let (prize, id) = (f("prize"), f("id"));
            let mut winners = read(WINNERS, 3);
            if let Some(i) = winners.iter().position(|w| w[1] == prize && w[2] == id) {
                winners.remove(i);
                write_all(WINNERS, &winners)?;
                if url == "/skip" {
                    append(ABSENT, &[&now(), &prize, &id])?;
                }
            }
            req.respond(Response::empty(204))
        }
        (Method::Get, "/export") if local => {
            let mut reports: Vec<Report> = (1..=games()).map(report).collect();
            if reports.iter().any(|r| !r.is_empty()) {
                reports.retain(|r| !r.is_empty());
            } else {
                reports.truncate(1);
            }
            let bytes = xlsx(&reports).map_err(std::io::Error::other)?;
            send_xlsx(req, bytes, "ASW-Event")
        }
        (Method::Get, "/people/export") if local => {
            let bytes = staff_xlsx(&report(game())).map_err(std::io::Error::other)?;
            send_xlsx(req, bytes, &format!("ASW-Staff-Game{}", game()))
        }
        _ => req.respond(Response::from_string("Not found").with_status_code(404)),
    }
}

/// Download as "<name>-<date>-<time>.xlsx".
fn send_xlsx(req: Request, bytes: Vec<u8>, name: &str) -> std::io::Result<()> {
    let when = chrono::Local::now().format("%Y%m%d-%H%M");
    req.respond(
        Response::from_data(bytes)
            .with_header(hdr(
                "Content-Type",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            ))
            .with_header(hdr(
                "Content-Disposition",
                &format!("attachment; filename=\"{name}-{when}.xlsx\""),
            )),
    )
}

/// Form sends only the digits; the "ASWVN" prefix is fixed. Accepts a pasted full ID too.
fn staff_id(input: &str) -> Option<String> {
    let up = input.trim().to_uppercase();
    let digits = up.strip_prefix("ASWVN").unwrap_or(&up);
    let ok = (3..=10).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit());
    ok.then(|| format!("ASWVN{digits}"))
}

/// Staff ID is unique: older data may hold repeats, keep the first entry per ID.
fn people() -> Vec<Row> {
    people_in(PEOPLE)
}

fn people_in(file: &str) -> Vec<Row> {
    let mut seen = std::collections::HashSet::new();
    read(file, 3)
        .into_iter()
        .filter(|r| seen.insert(r[1].clone()))
        .map(|mut r| {
            // Older rows have no email column: split it off the name, empty if absent.
            let (name, email) = r[2]
                .split_once('\t')
                .map_or((r[2].clone(), String::new()), |(n, e)| (n.into(), e.into()));
            r[2] = name;
            r.push(email);
            r
        })
        .collect()
}

/// shortcut: std's per-process random hasher keys, fine for a lucky draw; use a CSPRNG crate if prizes need audit-grade randomness.
fn random() -> u64 {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    );
    h.finish()
}

/// Picks a random participant for `prize`. Anyone who already won a prize is left out.
/// A win counts against a registration only if it came after it: someone who registers
/// again after "Reset list" starts fresh. Times are "YYYY-MM-DD HH:MM:SS", so text order works.
fn won_since(w: &Row, person: &Row) -> bool {
    w[2] == person[1] && w[0] >= person[0]
}

fn pick<'a>(
    people: &'a [Row],
    prizes: &[Row],
    winners: &[Row],
    prize: &str,
    rnd: u64,
) -> Result<&'a Row, &'static str> {
    let p = prizes
        .iter()
        .find(|p| p[0] == prize)
        .ok_or("Please choose a prize.")?;
    let qty: usize = p[1].parse().unwrap_or(0);
    if winners.iter().filter(|w| w[1] == prize).count() >= qty {
        return Err("All of this prize has been drawn.");
    }
    let pool: Vec<&Row> = people
        .iter()
        .filter(|r| !winners.iter().any(|w| won_since(w, r)))
        .collect();
    if pool.is_empty() {
        return Err("No one left to draw.");
    }
    Ok(pool[(rnd % pool.len() as u64) as usize])
}

/// Note text for a Staff ID: prizes won, and prizes skipped because they were absent.
fn note(winners: &[Row], absent: &[Row], id: &str) -> String {
    let w = won(winners, id);
    let a = won(absent, id);
    let mut out = Vec::new();
    if !w.is_empty() {
        out.push(format!("Winner: {}", w.join("; ")));
    }
    if !a.is_empty() {
        out.push(format!("Absent (skipped: {})", a.join("; ")));
    }
    out.join(" | ")
}

/// First prize, in the organiser's order, that still has draws left.
fn next_prize(prizes: &[Row], winners: &[Row]) -> Option<String> {
    prizes
        .iter()
        .find(|p| {
            let used = winners.iter().filter(|w| w[1] == p[0]).count();
            used < p[1].parse().unwrap_or(0)
        })
        .map(|p| p[0].clone())
}

/// Prize names this Staff ID won, for the list highlight and the Excel Note column.
fn won(winners: &[Row], id: &str) -> Vec<String> {
    winners
        .iter()
        .filter(|w| w[2] == id)
        .map(|w| w[1].clone())
        .collect()
}

fn won_by(winners: &[Row], person: &Row) -> Vec<String> {
    winners
        .iter()
        .filter(|w| won_since(w, person))
        .map(|w| w[1].clone())
        .collect()
}

/// Everything the Excel file shows for one game.
struct Report {
    game: u32,
    lists: Vec<(String, Vec<Row>)>, // one per "Reset list" (from its backup), then the current list
    prizes: Vec<Row>,
    winners: Vec<Row>,
    absent: Vec<Row>,
}

impl Report {
    fn is_empty(&self) -> bool {
        self.winners.is_empty() && self.lists.iter().all(|(_, l)| l.is_empty())
    }
}

fn report(g: u32) -> Report {
    let _in = in_game(g);
    // Every round of the day: history first, then the live round (tagged once there is history).
    let tagged = !read(HIST_PRIZES, 3).is_empty();
    let live = |rows: Vec<Row>, col: usize| -> Vec<Row> {
        rows.into_iter()
            .map(|mut r| {
                if tagged {
                    r[col] = format!("R{} · {}", round(), r[col]);
                }
                r
            })
            .collect()
    };
    let all = |hist: Vec<Row>, cur: Vec<Row>| hist.into_iter().chain(cur).collect::<Vec<_>>();
    let base = game_file(PEOPLE, g).len();
    let mut lists: Vec<(String, Vec<Row>)> = people_backups()
        .iter()
        .enumerate()
        .map(|(i, n)| {
            // "...txt.20261207-093500.bak" -> "Reg 1 (07.12 09h35)"
            let st = &n[base + 1..n.len() - 4];
            let when = match (st.get(6..8), st.get(4..6), st.get(9..11), st.get(11..13)) {
                (Some(d), Some(m), Some(h), Some(mi)) => format!(" ({d}.{m} {h}h{mi})"),
                _ => String::new(),
            };
            (format!("Reg {}{when}", i + 1), people_in(n))
        })
        .collect();
    let cur = if lists.is_empty() {
        "Participants".to_string()
    } else {
        format!("Reg {} (current)", lists.len() + 1)
    };
    lists.push((cur, people()));
    Report {
        game: g,
        lists,
        prizes: all(prizes_in(HIST_PRIZES), live(prizes(), 0)),
        winners: all(read(HIST_WINNERS, 3), live(read(WINNERS, 3), 1)),
        absent: all(read(HIST_ABSENT, 3), live(read(ABSENT, 3), 1)),
    }
}

/// Only the people now in this game's list; the file can be imported again.
fn staff_xlsx(g: &Report) -> Result<Vec<u8>, rust_xlsxwriter::XlsxError> {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let bold = rust_xlsxwriter::Format::new().set_bold();
    let ws = wb.add_worksheet().set_name("Staff List")?;
    let head = [
        ("No.", 6),
        ("Staff ID", 14),
        ("Full Name", 32),
        ("Registered", 20),
        ("Note", 40),
    ];
    for (c, (h, w)) in head.iter().enumerate() {
        ws.write_string_with_format(0, c as u16, *h, &bold)?;
        ws.set_column_width(c as u16, *w)?;
    }
    let people = g.lists.last().map_or(&[][..], |(_, l)| l);
    for (i, p) in people.iter().enumerate() {
        let row = i as u32 + 1;
        ws.write_number(row, 0, row as f64)?;
        let n = note(&g.winners, &g.absent, &p[1]);
        for (c, v) in [&p[1], &p[2], &p[0], &n].iter().enumerate() {
            ws.write_string(row, c as u16 + 1, *v)?;
        }
    }
    ws.autofilter(0, 0, people.len() as u32, head.len() as u16 - 1)?;
    ws.set_freeze_panes(1, 0)?;
    wb.save_to_buffer()
}

/// The latest real name of `id` in these lists (a name equal to the ID means none was given).
fn name_in(lists: &[(String, Vec<Row>)], id: &str) -> Option<String> {
    let mut rows = lists.iter().rev().flat_map(|(_, l)| l);
    rows.find(|p| p[1] == id && p[2] != id && !p[2].is_empty())
        .map(|p| p[2].clone())
}

/// Someone who registers with only a Staff ID may already be named in this or another game.
fn known_name(id: &str) -> Option<String> {
    let own = game();
    std::iter::once(own)
        .chain((1..=games()).filter(|g| *g != own))
        .find_map(|g| name_in(&report(g).lists, id))
}

/// "R2 · First Prize" -> ("2", "First Prize"); without a round tag the round is empty.
fn split_round(prize: &str) -> (&str, &str) {
    prize
        .strip_prefix('R')
        .and_then(|p| p.split_once(" · "))
        .filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or(("", prize))
}

/// Header and rows of the "Winners" sheet, in draw order, game by game.
fn winner_rows(games: &[Report]) -> Vec<Vec<String>> {
    let rounds = games.iter().any(|g| {
        let mut w = g.winners.iter();
        w.any(|w| !split_round(&w[1]).0.is_empty())
    });
    let mut head = vec![
        "Game",
        "Round",
        "Prize",
        "Value",
        "Staff ID",
        "Full Name",
        "Draw Time",
    ];
    if !rounds {
        head.remove(1);
    }
    let mut out = vec![head.into_iter().map(String::from).collect::<Vec<_>>()];
    for g in games {
        for w in &g.winners {
            let value = g.prizes.iter().find(|p| p[0] == w[1]).map_or("", |p| &p[2]);
            let name = name_in(&g.lists, &w[2])
                .or_else(|| games.iter().find_map(|o| name_in(&o.lists, &w[2])))
                .unwrap_or_else(|| "(no name given)".into());
            let (round, prize) = split_round(&w[1]);
            let mut row = vec![format!("Game {}", g.game)];
            if rounds {
                row.push(round.into());
            }
            row.extend([prize.into(), value.into(), w[2].clone(), name, w[0].clone()]);
            out.push(row);
        }
    }
    out
}

fn xlsx(games: &[Report]) -> Result<Vec<u8>, rust_xlsxwriter::XlsxError> {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let bold = rust_xlsxwriter::Format::new().set_bold();
    // write_string everywhere: text stays text, never runs as a formula.
    let many = games.len() > 1;
    // The results come first: that is the sheet people open the file for.
    let rows = winner_rows(games);
    let ws = wb.add_worksheet().set_name("Winners")?;
    for (i, r) in rows.iter().enumerate() {
        for (c, v) in r.iter().enumerate() {
            if i == 0 {
                ws.write_string_with_format(0, c as u16, v, &bold)?;
            } else {
                ws.write_string(i as u32, c as u16, v)?;
            }
        }
    }
    for (c, h) in rows[0].iter().enumerate() {
        let w = match h.as_str() {
            "Prize" => 24,
            "Full Name" => 32,
            "Draw Time" => 20,
            "Value" => 16,
            _ => 12,
        };
        ws.set_column_width(c as u16, w)?;
    }
    ws.autofilter(0, 0, rows.len() as u32 - 1, rows[0].len() as u16 - 1)?;
    ws.set_freeze_panes(1, 0)?;
    for (g, (sheet, people)) in games
        .iter()
        .flat_map(|g| g.lists.iter().map(move |l| (g, l)))
    {
        let sheet = if many {
            format!("G{} {sheet}", g.game)
        } else {
            sheet.clone()
        };
        let ws = wb.add_worksheet().set_name(sheet)?;
        for (c, h) in ["No.", "Time", "Staff ID", "Full Name", "Note"]
            .iter()
            .enumerate()
        {
            ws.write_string_with_format(0, c as u16, *h, &bold)?;
        }
        for (i, r) in people.iter().enumerate() {
            let row = i as u32 + 1;
            ws.write_number(row, 0, row as f64)?;
            for (c, v) in r.iter().take(3).enumerate() {
                ws.write_string(row, c as u16 + 1, v)?;
            }
            let n = note(&g.winners, &g.absent, &r[1]);
            if !n.is_empty() {
                ws.write_string(row, 4, n)?;
            }
        }
        for (c, w) in [6, 20, 14, 32, 40].iter().enumerate() {
            ws.set_column_width(c as u16, *w)?;
        }
    }
    wb.save_to_buffer()
}

/// Networks this computer is on, refreshed in the background (asking Windows takes a moment).
struct Net {
    all: Vec<(String, IpAddr)>,  // adapter name, IPv4 address
    auto: Option<IpAddr>,        // the address Windows itself would use
    wifi: Vec<(String, String)>, // adapter name, Wi-Fi name it is connected to
    phones: Vec<(IpAddr, u64)>, // other devices that opened the page at the current address, last time
    url: String,                // the address those phones used
}
static NET: Mutex<Net> = Mutex::new(Net {
    all: Vec::new(),
    auto: None,
    wifi: Vec::new(),
    phones: Vec::new(),
    url: String::new(),
});

fn net() -> std::sync::MutexGuard<'static, Net> {
    NET.lock().unwrap_or_else(|e| e.into_inner())
}

fn usable(ip: &IpAddr) -> bool {
    matches!(ip, IpAddr::V4(a) if !a.is_loopback() && !a.is_link_local() && !a.is_unspecified())
}

fn scan_networks(wifi_too: bool) {
    let mut all = local_ip_address::list_afinet_netifas().unwrap_or_default();
    all.retain(|(_, ip)| usable(ip));
    let auto = local_ip_address::local_ip().ok().filter(usable);
    let wifi = wifi_too.then(|| {
        run_hidden("netsh", &["wlan", "show", "interfaces"])
            .map(|t| wifi_names(&t))
            .unwrap_or_default()
    });
    let mut n = net();
    (n.all, n.auto) = (all, auto);
    if let Some(w) = wifi {
        n.wifi = w;
    }
}

/// (adapter, Wi-Fi name) pairs in `netsh wlan show interfaces` output. Labels are translated by
/// Windows except "SSID"; the adapter name is the first value of its block. Names that are not plain
/// ASCII arrive garbled, so they are left out rather than reported as a wrong network.
fn wifi_names(netsh: &str) -> Vec<(String, String)> {
    let mut v = Vec::new();
    let mut adapter = "";
    for l in netsh.lines() {
        let Some((k, val)) = l.split_once(" : ").map(|(k, x)| (k.trim(), x.trim())) else {
            if l.trim().is_empty() {
                adapter = "";
            }
            continue;
        };
        if adapter.is_empty() {
            adapter = val;
        } else if k == "SSID" && !val.is_empty() && val.is_ascii() {
            v.push((adapter.to_string(), val.to_string()));
        }
    }
    v
}

/// Adapter and address in the QR code: the organiser's choice while that network is up, else automatic.
fn reg_net(n: &Net, chosen: &str) -> Option<(String, IpAddr)> {
    n.all
        .iter()
        .find(|(name, _)| !chosen.is_empty() && name == chosen)
        .or_else(|| n.all.iter().find(|(_, ip)| Some(*ip) == n.auto))
        .or(n.all.first())
        .cloned()
}

fn reg_url(n: &Net) -> String {
    let ip = reg_net(n, &setting("net")).map_or("?".into(), |(_, ip)| ip.to_string());
    format!("http://{ip}:{PORT}/")
}

/// A page opened from another device through the address in the QR code proves the network works.
fn note_phone(req: &Request) {
    let Some(from) = req.remote_addr().map(|a| a.ip()) else {
        return;
    };
    let host = req.headers().iter().find(|h| h.field.equiv("Host"));
    let used = format!("http://{}/", host.map_or("", |h| h.value.as_str()));
    let mut n = net();
    if from.is_loopback() || n.all.iter().any(|(_, ip)| *ip == from) || used != reg_url(&n) {
        return;
    }
    if n.url != used {
        n.phones.clear();
        n.url = used;
    }
    n.phones.retain(|(ip, _)| *ip != from);
    n.phones.push((from, epoch()));
}

/// The network check box: address in the QR code, networks to choose from, phones seen on it.
fn net_json() -> String {
    let n = net();
    let (url, chosen) = (reg_url(&n), setting("net"));
    let cur = reg_net(&n, &chosen);
    let seen: &[(IpAddr, u64)] = if n.url == url { &n.phones } else { &[] };
    let wifi = |name: &str| {
        let w = n.wifi.iter().find(|(a, _)| a == name);
        js(w.map_or("", |(_, ssid)| ssid))
    };
    let list: Vec<String> = n
        .all
        .iter()
        .map(|(name, ip)| {
            format!(
                "{{\"name\":{},\"ip\":\"{ip}\",\"wifi\":{},\"used\":{}}}",
                js(name),
                wifi(name),
                cur.as_ref().is_some_and(|c| c.1 == *ip)
            )
        })
        .collect();
    format!(
        "{{\"url\":{},\"chosen\":{},\"seen\":{},\"live\":{},\"last\":{},\"list\":[{}]}}",
        js(&url),
        js(&chosen),
        seen.len(),
        // An open page asks every 2 s; a locked phone stops asking.
        seen.iter().filter(|(_, t)| epoch() - t < 10).count(),
        seen.iter().map(|(_, t)| *t).max().unwrap_or(0),
        list.join(",")
    )
}

fn reg_qr(url: &str) -> String {
    qrcode::QrCode::new(url)
        .map(|c| {
            c.render::<qrcode::render::svg::Color>()
                .min_dimensions(200, 200)
                .build()
        })
        .unwrap_or_default()
}

fn admin_page() -> String {
    let url = reg_url(&net());
    ADMIN
        .replace("{QR}", &reg_qr(&url))
        .replace("{URL}", &url)
        .replace("{VER}", env!("CARGO_PKG_VERSION"))
}

fn title() -> String {
    [
        setting("title"),
        clean(&fs::read_to_string(path(OLD_TITLE)).unwrap_or_default()),
    ]
    .into_iter()
    .find(|t| !t.is_empty())
    .unwrap_or_else(|| "ASW Event".into())
}

/// Wi-Fi join QR payload (the format phone cameras understand).
fn wifi_qr(ssid: &str, pass: &str) -> String {
    let e = |s: &str| {
        s.chars()
            .flat_map(|c| {
                let esc = matches!(c, '\\' | ';' | ',' | ':' | '"');
                esc.then_some('\\').into_iter().chain([c])
            })
            .collect::<String>()
    };
    if pass.is_empty() {
        format!("WIFI:T:nopass;S:{};;", e(ssid))
    } else {
        format!("WIFI:T:WPA;S:{};P:{};;", e(ssid), e(pass))
    }
}

/// Until when (epoch seconds) phones must not learn the newest winner: the wheel is still turning on
/// the big screen. The organiser's page ends it with /shown; the time limit covers a page that was closed.
static HOLD: AtomicU64 = AtomicU64::new(0);
const HOLD_MAX: u64 = 90; // longer than the longest draw: 5 spins and a suspense finish take about 60 s

fn wheel_turning() -> bool {
    epoch() < HOLD.load(Ordering::Relaxed)
}

/// What a phone sees: registration state, its own registration, the draw in progress.
fn phone_json(me: Option<&str>) -> String {
    let (people, mut winners, prizes) = (people(), read(WINNERS, 3), prizes());
    if wheel_turning() {
        winners.pop();
    }
    let mine = me.and_then(|id| people.iter().find(|r| r[1] == id));
    let next = next_prize(&prizes, &winners)
        .and_then(|n| prizes.iter().find(|p| p[0] == n))
        .map_or("null".into(), |p| {
            format!("{{\"name\":{},\"value\":{}}}", js(&p[0]), js(&p[2]))
        });
    let last = winners.last().map_or("null".into(), |w| {
        let name = people.iter().find(|r| r[1] == w[2]).map_or("", |r| &r[2]);
        format!(
            "{{\"prize\":{},\"id\":{},\"name\":{}}}",
            js(&w[1]),
            js(&w[2]),
            js(name)
        )
    });
    format!(
        "{{\"title\":{},\"open\":{},\"closeAt\":{},\"now\":{},\"count\":{},\"me\":{},\"next\":{next},\"last\":{last},\"canSpin\":{},\"pending\":{},\"askEmail\":{},\"askName\":{}}}",
        js(&title()),
        reg_open(),
        setting("close_at").parse::<u64>().unwrap_or(0),
        epoch(),
        people.len(),
        mine.map_or("null".into(), |r| format!("{{\"id\":{},\"name\":{}}}", js(&r[1]), js(&r[2]))),
        me.is_some_and(can_spin),
        !setting("remote").is_empty(),
        false /* working email option removed */,
        setting("ask_name") == "on"
    )
}

/// Everything the admin page shows, polled every few seconds.
fn state_json() -> String {
    let (people, prizes, winners, absent) = (people(), prizes(), read(WINNERS, 3), read(ABSENT, 3));
    let hist = read(HIST_WINNERS, 3);
    let name_of = |id: &str| {
        people
            .iter()
            .find(|r| r[1] == id)
            .map_or("", |r| &r[2])
            .to_string()
    };
    let list = |v: Vec<String>| v.iter().map(|x| js(x)).collect::<Vec<_>>().join(",");
    let per_game: Vec<String> = (1..=games())
        .map(|g| {
            let _in = in_game(g);
            format!(
                "{{\"prizes\":[{}],\"drawn\":{}}}",
                list(read(PRIZES, 3).iter().map(|p| p[0].clone()).collect()),
                read(WINNERS, 3).len()
            )
        })
        .collect();
    let ppl: Vec<String> = people
        .iter()
        .map(|r| {
            format!(
                "{{\"id\":{},\"name\":{},\"time\":{},\"prizes\":[{}],\"past\":[{}],\"absent\":{}}}",
                js(&r[1]),
                js(&r[2]),
                js(r[0].get(11..16).unwrap_or("")),
                list(won_by(&winners, r)),
                list(won_by(&hist, r)),
                absent.iter().any(|a| a[2] == r[1])
            )
        })
        .collect();
    let prz: Vec<String> = prizes
        .iter()
        .map(|p| {
            let ws: Vec<String> = winners
                .iter()
                .filter(|w| w[1] == p[0])
                .map(|w| format!("{{\"id\":{},\"name\":{}}}", js(&w[2]), js(&name_of(&w[2]))))
                .collect();
            format!(
                "{{\"name\":{},\"qty\":{},\"value\":{},\"spins\":{},\"suspense\":{},\"winners\":[{}]}}",
                js(&p[0]),
                p[1].parse::<u32>().unwrap_or(0),
                js(&p[2]),
                p[3].parse::<u32>().unwrap_or(1),
                p[4] == "on",
                ws.join(",")
            )
        })
        .collect();
    format!(
        "{{\"net\":{},\"pretest\":{},\"musicVideo\":{},\"games\":[{}],\"game\":{},\"tests\":{},\"title\":{},\"ssid\":{},\"pass\":{},\"winnerSpin\":{},\"mascot\":{},\"askEmail\":{},\"askName\":{},\"oneDevice\":{},\"chars\":{},\"phrases\":{},\"regOpen\":{},\"closeAt\":{},\"now\":{},\"remote\":{},\"bg\":{},\"music\":{},\"hub\":{},\"bgVideo\":{},\"round\":{},\"repeatWin\":{},\"contMins\":{},\"contPhrases\":{},\"winPhrases\":{},\"yt\":{},\"canUndo\":{},\"history\":[{}],\"theme\":{},\"absentSecs\":{},\"people\":[{}],\"prizes\":[{}]}}",
        net_json(),
        js(&setting("pretest")),
        music_is_video(),
        per_game.join(","),
        game(),
        people.iter().filter(|r| is_test(&r[1])).count(),
        js(&title()),
        js(&setting("ssid")),
        js(&setting("pass")),
        setting("winner_spin") == "on",
        setting("mascot") != "off",
        false /* working email option removed */,
        setting("ask_name") == "on",
        setting("one_device") != "off",
        js(&setting("chars")),
        js(&setting("phrases")),
        reg_open(),
        setting("close_at").parse::<u64>().unwrap_or(0),
        epoch(),
        js(&setting("remote")),
        mtime(BG),
        mtime(MUSIC),
        mtime(HUB),
        setting("bg_video") == "on",
        round(),
        false, // earlier winners never win again; they register again after "Reset list"
        setting("cont_mins").parse::<u32>().unwrap_or(15).clamp(1, 120),
        js(&setting("cont_phrases")),
        js(&setting("win_phrases")),
        js(&setting("yt")),
        last_reset().is_some(),
        hist.iter()
            .map(|w| format!("{{\"prize\":{},\"id\":{},\"name\":{}}}", js(&w[1]), js(&w[2]), js(&name_of(&w[2]))))
            .collect::<Vec<_>>()
            .join(","),
        js(&setting("theme")),
        setting("absent_secs").parse::<u32>().unwrap_or(0).min(120),
        ppl.join(","),
        prz.join(",")
    )
}

/// JSON string literal; `<` escaped so the text is also safe inside HTML.
fn js(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '<' => o.push_str("\\u003c"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn html(s: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    // no-store: after an update the browser must never show a cached old page.
    Response::from_string(s)
        .with_header(hdr("Content-Type", "text/html; charset=utf-8"))
        .with_header(hdr("Cache-Control", "no-store"))
}

fn hdr(k: &str, v: &str) -> Header {
    Header::from_bytes(k, v).expect("valid header")
}

fn field(body: &str, key: &str) -> Option<String> {
    body.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| url_decode(v))
    })
}

fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Bytes with HTTP Range support: browsers need it to loop and seek audio.
/// MP4 ("ftyp" box) or WebM (EBML header): the background is then played as a looping video.
fn is_video(d: &[u8]) -> bool {
    d.get(4..8) == Some(b"ftyp") || d.starts_with(&[0x1A, 0x45, 0xDF, 0xA3])
}

fn music_is_video() -> bool {
    let mut head = [0; 12];
    fs::File::open(path(MUSIC))
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && is_video(&head)
        && !head[8..].starts_with(b"M4A") // sound only
}

/// Serve an uploaded file, reading only the requested range (videos can be large).
fn send_file(req: Request, file: PathBuf) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom};
    let Ok(mut f) = fs::File::open(file) else {
        return req.respond(Response::empty(404));
    };
    let len = f.metadata()?.len() as usize;
    let range = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Range"))
        .and_then(|h| byte_range(h.value.as_str(), len));
    // shortcut: open-ended ranges are served in 8 MB chunks; the browser asks for the rest.
    let (a, b, partial) = match range {
        Some((a, b)) => (a, b.min(a + (8 << 20) - 1), true),
        None => (0, len.saturating_sub(1), false),
    };
    let mut buf = vec![0; if len == 0 { 0 } else { b - a + 1 }];
    f.seek(SeekFrom::Start(a as u64))?;
    f.read_exact(&mut buf)?;
    let res = Response::from_data(buf);
    let res = if partial {
        res.with_status_code(206)
            .with_header(hdr("Content-Range", &format!("bytes {a}-{b}/{len}")))
    } else {
        res
    };
    req.respond(
        res.with_header(hdr("Accept-Ranges", "bytes"))
            .with_header(hdr("Cache-Control", "no-cache")),
    )
}

fn send_bytes(req: Request, data: &[u8]) -> std::io::Result<()> {
    let range = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Range"))
        .and_then(|h| byte_range(h.value.as_str(), data.len()));
    let res = match range {
        Some((a, b)) => Response::from_data(data[a..=b].to_vec())
            .with_status_code(206)
            .with_header(hdr(
                "Content-Range",
                &format!("bytes {a}-{b}/{}", data.len()),
            )),
        None => Response::from_data(data.to_vec()),
    };
    req.respond(
        res.with_header(hdr("Accept-Ranges", "bytes"))
            .with_header(hdr("Cache-Control", "no-cache")),
    )
}

/// `bytes=a-b` / `bytes=a-` → inclusive byte range within `len`.
fn byte_range(v: &str, len: usize) -> Option<(usize, usize)> {
    let (a, b) = v.strip_prefix("bytes=")?.split_once('-')?;
    let a: usize = a.trim().parse().ok()?;
    let b = b
        .trim()
        .parse()
        .unwrap_or(len.checked_sub(1)?)
        .min(len.checked_sub(1)?);
    (a <= b).then_some((a, b))
}

/// Modified time, a cache-buster for uploaded files; 0 = no file.
fn mtime(file: &str) -> u64 {
    fs::metadata(path(file))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// Mascot phrases: one per line in the form, stored on one line split by `|`.
fn phrases(s: &str) -> String {
    s.lines()
        .map(|l| clean(&l.replace('|', "/")))
        .filter(|l| !l.is_empty())
        .take(50)
        .collect::<Vec<_>>()
        .join("|")
}

/// One line, no tabs, bounded length: keeps the data files one record per line.
/// Loose check: one @, something before it, a dot in the domain, no spaces.
fn valid_email(e: &str) -> bool {
    e.len() <= 80
        && !e.contains(char::is_whitespace)
        && e.split_once('@').is_some_and(|(u, d)| {
            !u.is_empty()
                && !d.contains('@')
                && d.contains('.')
                && !d.starts_with('.')
                && !d.ends_with('.')
        })
}

fn clean(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(80)
        .collect()
}

const ADMIN: &str = include_str!("admin.html");
const PHONE: &str = include_str!("phone.html");
const APPLAUSE: &[u8] = include_bytes!("applause.mp3");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(byte_range("bytes=0-", 10), Some((0, 9)));
        assert_eq!(byte_range("bytes=2-4", 10), Some((2, 4)));
        assert_eq!(byte_range("bytes=5-99", 10), Some((5, 9)));
        assert_eq!(byte_range("bytes=12-", 10), None);
        assert_eq!(byte_range("bytes=0-", 0), None);
    }

    #[test]
    fn phrases_one_line() {
        assert_eq!(phrases("Hi there\r\n\n  a|b \tc\n"), "Hi there|a/b c");
    }

    fn row(a: &str, b: &str, c: &str) -> Row {
        vec![a.into(), b.into(), c.into()]
    }

    #[test]
    fn decodes_form_fields() {
        let body = "id=aswvn083&name=Nguy%E1%BB%85n+V%C4%83n+A";
        assert_eq!(field(body, "id").unwrap(), "aswvn083");
        assert_eq!(field(body, "name").unwrap(), "Nguyễn Văn A");
        assert_eq!(url_decode("50%"), "50%");
        assert_eq!(clean(" a\tb \n c "), "a b c");
    }

    #[test]
    fn staff_id_prefix() {
        assert_eq!(staff_id("083").unwrap(), "ASWVN083");
        assert_eq!(staff_id("aswvn083").unwrap(), "ASWVN083");
        assert_eq!(staff_id("83"), None);
        assert_eq!(staff_id("08a3"), None);
    }

    #[test]
    fn games_have_own_files() {
        assert_eq!(game_file(PEOPLE, 1), "asw-event-data.txt");
        assert_eq!(game_file(PEOPLE, 2), "asw-event-game2-data.txt");
        let bak = "asw-event-data.txt.20261207-093500.bak";
        let bak2 = game_file(bak, 2);
        assert_eq!(bak2, "asw-event-game2-data.txt.20261207-093500.bak");
        assert_eq!(game_file(&bak2, 2), bak2); // an actual name is not mapped twice
        assert_eq!(game_file(IPS, 2), "asw-event-game2-ips.txt");
        assert_eq!(game_file(SETTINGS, 2), SETTINGS);
        assert_eq!(game_key("closed", 2), "game2.closed");
        assert_eq!(game_key("title", 2), "title");
    }

    #[test]
    fn winners_sheet_has_game_prize_and_name() {
        let r = |v: [&str; 3]| v.map(String::from).to_vec();
        let g = |game, name: &str, prize: &str, value: &str| Report {
            game,
            lists: vec![("L".into(), vec![r(["t", "ASWVN083", name])])],
            prizes: vec![r([prize, "1", value])],
            winners: vec![r(["09:00", prize, "ASWVN083"])],
            absent: vec![],
        };
        // Game 2 was joined with the ID only, so the name comes from game 1.
        let rows = winner_rows(&[
            g(1, "Quốc An", "Giải Ba", "100k"),
            g(2, "ASWVN083", "R2 · Giải Ba", "150k"),
        ]);
        assert_eq!(rows[0][..3], ["Game", "Round", "Prize"]);
        assert_eq!(
            rows[1],
            [
                "Game 1",
                "",
                "Giải Ba",
                "100k",
                "ASWVN083",
                "Quốc An",
                "09:00"
            ]
        );
        assert_eq!(
            rows[2],
            [
                "Game 2",
                "2",
                "Giải Ba",
                "150k",
                "ASWVN083",
                "Quốc An",
                "09:00"
            ]
        );
        let alone = winner_rows(&[g(1, "ASWVN083", "Rượu · vang", "")]);
        assert_eq!(alone[1][1], "Rượu · vang");
        assert_eq!(alone[1][4], "(no name given)");
    }

    #[test]
    fn quits_only_after_the_last_page_closes() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let pid = || Some("42".to_string());
        let mut tabs = Tabs::default();
        tabs.check(at(0), |_| false);
        assert!(tabs.quit_at.is_none()); // nothing opened yet
        tabs.seen("a", t, pid);
        tabs.seen("b", t, pid);
        tabs.bye("a", at(1));
        assert!(tabs.quit_at.is_none()); // b is still open
        tabs.bye("b", at(2));
        assert_eq!(tabs.quit_at, Some(at(10)));
        tabs.seen("b", at(3), pid); // late poll of the closed page
        assert!(tabs.quit_at.is_some());
        tabs.seen("c", at(4), pid); // reload
        assert!(tabs.quit_at.is_none());
        tabs.check(at(500), |_| true); // silent, but the browser still runs
        assert!(tabs.quit_at.is_none());
        tabs.seen("c", at(600), pid);
        tabs.check(at(605), |_| false); // polled just now
        assert!(tabs.quit_at.is_none());
        tabs.check(at(620), |p| p != "42"); // browser gone
        assert_eq!(tabs.quit_at, Some(at(620)));
    }

    #[test]
    fn finds_the_browser_process() {
        let out = format!(
            "  TCP  0.0.0.0:{PORT}  0.0.0.0:0  LISTENING  7\r\n  TCP  127.0.0.1:{PORT}  127.0.0.1:5000  ESTABLISHED  7\r\n  TCP  127.0.0.1:5000  127.0.0.1:{PORT}  ESTABLISHED  42\r\n"
        );
        assert_eq!(pid_of(&out, 5000).as_deref(), Some("42"));
        assert_eq!(pid_of(&out, 5001), None);
    }

    #[test]
    fn imports_list() {
        let have = vec![row("t", "ASWVN083", "Ann")];
        let text =
            "083\tAnn again\nASWVN084\tNguyễn  Văn A\r\n84\tToo short\n084\tRepeat\n085\t\n\n";
        let got = import_rows(text, &have, "now");
        assert_eq!(
            got,
            [
                ["now", "ASWVN084", "Nguyễn Văn A", ""],
                ["now", "ASWVN085", "ASWVN085", ""]
            ]
        );
    }

    #[test]
    fn netstat_parse() {
        let out = "  Proto  Local Address   Foreign Address  State      PID\n  TCP    0.0.0.0:8090    0.0.0.0:0        LISTENING  4321\n  TCP    [::]:8090       [::]:0           LISTENING  4321\n  TCP    0.0.0.0:18090   0.0.0.0:0        LISTENING  99\n  TCP    192.168.1.2:8090 1.2.3.4:5000    ESTABLISHED 4321\n";
        assert_eq!(listening_pids(out, 8090), ["4321"]);
    }

    #[test]
    fn draw_rules() {
        let people = vec![row("t", "A1", "Ann"), row("t", "B2", "Bob")];
        let prizes = vec![row("First", "1", "TV"), row("Second", "2", "Bag")];
        let won_a = vec![row("t", "Second", "A1")];
        // A1 already won, so is never picked again.
        for r in 0..4 {
            assert_eq!(pick(&people, &prizes, &won_a, "First", r).unwrap()[1], "B2");
        }
        // Quantity used up, unknown prize, nobody left.
        let full = vec![row("t", "First", "A1")];
        assert!(pick(&people, &prizes, &full, "First", 0).is_err());
        assert!(pick(&people, &prizes, &[], "Nope", 0).is_err());
        // A win from before a fresh registration does not count.
        let fresh = vec![row("2026-01-02 10:00:00", "A1", "Ann")];
        let old = vec![row("2026-01-01 09:00:00", "Second", "A1")];
        assert_eq!(pick(&fresh, &prizes, &old, "First", 0).unwrap()[1], "A1");
        let both = vec![row("t", "Second", "A1"), row("t", "Second", "B2")];
        assert!(pick(&people, &prizes, &both, "First", 0).is_err());
    }

    /// The only test that touches data files (they live next to the test exe).
    #[test]
    fn edited_id_keeps_earlier_round_win() {
        let files = [
            PEOPLE,
            WINNERS,
            ABSENT,
            HIST_WINNERS,
            HIST_ABSENT,
            TOKENS,
            IPS,
        ];
        write_all(PEOPLE, &[row("2026-01-01 08:00:00", "ASWVN083", "Ann")]).unwrap();
        let win = row("2026-01-01 09:00:00", "R1 · First", "ASWVN083");
        write_all(HIST_WINNERS, &[win]).unwrap();
        let away = row("2026-01-01 09:00:00", "R1 · Second", "ASWVN083");
        write_all(HIST_ABSENT, &[away]).unwrap();
        edit_person("ASWVN083", "ASWVN084", "Ann").unwrap();
        let (person, won, away) = (people(), read(HIST_WINNERS, 3), read(HIST_ABSENT, 3));
        for f in files {
            let _ = fs::remove_file(path(f));
        }
        assert_eq!(person[0][1], "ASWVN084");
        assert!(won_since(&won[0], &person[0]));
        assert_eq!(away[0][2], "ASWVN084");
    }

    #[test]
    fn old_files_move_into_the_data_folder() {
        let dir = std::env::temp_dir().join(format!("asw-tidy-{}", std::process::id()));
        let data = dir.join(DATA_DIR);
        fs::create_dir_all(&data).unwrap();
        let bak = "asw-event-game2-data.txt.20261207-093500.bak";
        let moved = [PEOPLE, "asw-event-game2-ips.txt", BG, MUSIC, bak];
        let stay = ["asw-event.exe", "asw-event-old-4.0.18.exe", "my.txt"];
        for f in moved.iter().chain(&stay) {
            fs::write(dir.join(f), f).unwrap();
        }
        fs::write(data.join(WINNERS), "inside").unwrap();
        fs::write(dir.join(WINNERS), "loose").unwrap();
        assert_eq!(path_in(&dir, PEOPLE), dir.join(PEOPLE)); // not moved yet: still found
        tidy(&dir);
        for f in moved {
            assert!(!dir.join(f).exists());
            assert_eq!(fs::read_to_string(path_in(&dir, f)).unwrap(), f);
        }
        assert!(stay.iter().all(|f| dir.join(f).exists()));
        assert_eq!(fs::read_to_string(data.join(WINNERS)).unwrap(), "inside");
        let kept = fs::read_dir(&data).unwrap().flatten();
        let kept = kept.filter(|e| e.path().extension().is_some_and(|x| x == "loose"));
        assert_eq!(kept.count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn network_choice_and_wifi_names() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let mut n = Net {
            all: vec![
                ("Ethernet".into(), ip("10.0.0.5")),
                ("Wi-Fi".into(), ip("192.168.1.7")),
            ],
            auto: Some(ip("10.0.0.5")),
            wifi: vec![],
            phones: vec![],
            url: String::new(),
        };
        assert_eq!(reg_net(&n, "").unwrap().0, "Ethernet");
        assert_eq!(reg_net(&n, "Wi-Fi").unwrap().1, ip("192.168.1.7"));
        n.all.pop(); // the chosen network went away
        assert_eq!(reg_net(&n, "Wi-Fi").unwrap().0, "Ethernet");
        n.all.clear();
        assert!(reg_net(&n, "Wi-Fi").is_none());
        assert!(!usable(&ip("169.254.1.1")) && !usable(&ip("127.0.0.1")) && !usable(&ip("::1")));
        let out = "\r\nThere are 2 interfaces on the system:\r\n\r\n    Name                   : Wi-Fi\r\n    Physical address       : aa:bb:cc\r\n    State                  : connected\r\n    SSID                   : Level 6\r\n    BSSID                  : 11:22:33\r\n\r\n    Name                   : Wi-Fi 2\r\n    State                  : disconnected\r\n";
        assert_eq!(wifi_names(out), [("Wi-Fi".into(), "Level 6".into())]);
    }

    #[test]
    fn json_escapes() {
        assert_eq!(js("a\"b\\<\n"), "\"a\\\"b\\\\\\u003c\\u000a\"");
    }

    #[test]
    fn next_prize_in_order() {
        let prizes = vec![row("Special", "1", ""), row("First", "2", "")];
        assert_eq!(next_prize(&prizes, &[]).unwrap(), "Special");
        let won = vec![row("t", "Special", "A1")];
        assert_eq!(next_prize(&prizes, &won).unwrap(), "First");
        let all = vec![
            row("t", "Special", "A1"),
            row("t", "First", "B"),
            row("t", "First", "C"),
        ];
        assert!(next_prize(&prizes, &all).is_none());
    }

    #[test]
    fn wifi_payload() {
        assert_eq!(
            wifi_qr("Event;1", "p:w"),
            "WIFI:T:WPA;S:Event\\;1;P:p\\:w;;"
        );
        assert_eq!(wifi_qr("Open", ""), "WIFI:T:nopass;S:Open;;");
    }

    #[test]
    fn test_ids() {
        assert!(is_test("ASWVN99001") && is_test("ASWVN99050"));
        assert!(!is_test("ASWVN99051") && !is_test("ASWVN083") && !is_test("ASWVN099001"));
    }

    #[test]
    fn video_sniff() {
        assert!(is_video(b"\0\0\0\x20ftypisom"));
        assert!(is_video(&[0x1A, 0x45, 0xDF, 0xA3, 1]));
        assert!(!is_video(b"\x89PNG\r\n\x1a\n"));
        assert!(!is_video(b""));
    }

    #[test]
    fn emails() {
        assert!(valid_email("an.nguyen@asw.com.vn"));
        for bad in [
            "",
            "an",
            "an@",
            "@asw.com",
            "an@asw",
            "a n@asw.com",
            "a@b@c.com",
            "a@.com",
        ] {
            assert!(!valid_email(bad), "{bad}");
        }
    }

    #[test]
    fn note_text() {
        let w = vec![row("t", "First", "A1")];
        let a = vec![row("t", "Second", "A1")];
        assert_eq!(
            note(&w, &a, "A1"),
            "Winner: First | Absent (skipped: Second)"
        );
        assert_eq!(note(&w, &a, "B2"), "");
    }

    #[test]
    fn xlsx_builds() {
        let people = vec![row("t", "ASWVN083", "=1+1")];
        let prizes = vec![row("First", "1", "TV")];
        let winners = vec![row("t", "First", "ASWVN083")];
        let game = |game| Report {
            game,
            lists: vec![
                ("Reg 1 (07.12 09h35)".to_string(), people.clone()),
                ("Reg 2 (current)".to_string(), people.clone()),
            ],
            prizes: prizes.clone(),
            winners: winners.clone(),
            absent: vec![],
        };
        assert!(xlsx(&[game(1)]).unwrap().starts_with(b"PK"));
        // Sheet names must stay unique when both games are exported.
        assert!(xlsx(&[game(1), game(2)]).unwrap().starts_with(b"PK"));
    }
}
