//! Pre-event test: a second, hidden copy of this program works on a temporary copy of the data files.
//! It lets 100 simulated phones register, draws every prize that is left and exports the results,
//! so the real lists are never touched and the page stays usable meanwhile.

use super::*;
use std::net::{SocketAddr, TcpStream};
use std::sync::OnceLock;

const FLAG: &str = "--pretest";
const PREFIX: &str = "asw-event-pretest-";
const PHONES: usize = 100;

/// Set only in the test copy: the folder that stands in for the one of the exe.
pub static DIR: OnceLock<PathBuf> = OnceLock::new();

/// Is a test running, and what the last one found: (ok | warn | bad, title, detail).
static LAST: Mutex<(bool, Vec<Check>)> = Mutex::new((false, Vec::new()));
type Check = (String, String, String);

fn last() -> std::sync::MutexGuard<'static, (bool, Vec<Check>)> {
    LAST.lock().unwrap_or_else(|e| e.into_inner())
}

fn check(status: &str, title: &str, detail: impl Into<String>) -> Check {
    (
        status.into(),
        title.into(),
        detail.into().replace(['\t', '\n', '\r'], " "),
    )
}

pub fn json_text() -> String {
    let l = last();
    let rows: Vec<String> =
        l.1.iter()
            .map(|(s, t, d)| format!("{{\"s\":{},\"t\":{},\"d\":{}}}", js(s), js(t), js(d)))
            .collect();
    format!("{{\"running\":{},\"rows\":[{}]}}", l.0, rows.join(","))
}

/// Copy the data (small text files only) and start the test copy in the background.
pub fn start() {
    if std::mem::replace(&mut last().0, true) {
        return; // already running
    }
    let dir = std::env::temp_dir().join(format!("{PREFIX}{:016x}", random()));
    let first = match copy_data(&exe_dir(), &dir).and_then(|()| probe()) {
        Ok(()) => check("ok", "Results can be saved on this computer", ""),
        Err(e) => {
            let _ = fs::remove_dir_all(&dir);
            let why = format!(
                "{e}. Free some disk space, or move the app to a normal folder such as Documents."
            );
            *last() = (
                false,
                vec![check("bad", "The app cannot write its files", why)],
            );
            return;
        }
    };
    std::thread::spawn(move || {
        let exe = std::env::current_exe().unwrap_or_default();
        let out = run_hidden(&exe.to_string_lossy(), &[FLAG, &dir.to_string_lossy()]);
        let _ = fs::remove_dir_all(&dir);
        let mut rows = parse(&out.unwrap_or_default());
        if rows.is_empty() {
            let why = "Run it again. If it keeps failing, antivirus may be blocking the app.";
            rows.push(check("bad", "The automatic test did not finish", why));
        }
        rows.insert(0, first);
        *last() = (false, rows);
    });
}

fn parse(out: &str) -> Vec<Check> {
    out.lines()
        .filter_map(|l| {
            let mut c = l.splitn(3, '\t').map(str::to_string);
            Some((c.next()?, c.next()?, c.next()?))
        })
        .collect()
}

/// The live text files only: no pictures or music, no old backups except the staff lists that
/// the Excel export reads.
fn copy_data(from: &Path, to: &Path) -> std::io::Result<()> {
    let into = to.join(DATA_DIR);
    fs::create_dir_all(&into)?;
    for dir in [from.join(DATA_DIR), from.to_path_buf()] {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let ours = name.starts_with("asw-event-") && name.contains(".txt");
            let dest = into.join(&name);
            if ours && e.path().is_file() && !dest.exists() {
                fs::copy(e.path(), dest)?;
            }
        }
    }
    Ok(())
}

/// Write, read back and remove a small file where the real results go.
fn probe() -> std::io::Result<()> {
    let file = path("asw-event-write-test.tmp");
    let text = "x".repeat(64 << 10);
    fs::write(&file, &text)?;
    let same = fs::read_to_string(&file)? == text;
    fs::remove_file(&file)?;
    same.then_some(())
        .ok_or_else(|| std::io::Error::other("A saved file came back different"))
}

/// In the test copy, runs the test and returns true; the program must then end.
pub fn is_test_copy() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_none_or(|a| a != FLAG) {
        return false;
    }
    let Some(dir) = args.get(1).map(PathBuf::from) else {
        return true;
    };
    // Only ever a folder made by `start`, never real data.
    let made = dir
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with(PREFIX));
    if !made || !dir.join(DATA_DIR).is_dir() || DIR.set(dir.clone()).is_err() {
        return true;
    }
    let late = dir.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(60));
        let _ = fs::remove_dir_all(late);
        std::process::exit(1);
    });
    // Any free port, this computer only: no clash with the running app, no firewall question.
    if let Ok(server) = Server::http(("127.0.0.1", 0)) {
        if let Some(addr) = server.server_addr().to_ip() {
            std::thread::spawn(move || {
                for req in server.incoming_requests() {
                    let _ = handle(req);
                }
            });
            for (s, t, d) in run(addr) {
                println!("{s}\t{t}\t{d}");
            }
        }
    }
    let _ = fs::remove_dir_all(dir);
    true
}

/// One request, as a phone (with its own Wi-Fi address) or as the organiser's page.
/// Returns the status code and the body.
fn ask(to: SocketAddr, phone: Option<usize>, call: &str, body: &str) -> Option<(u16, Vec<u8>)> {
    let mut s = TcpStream::connect_timeout(&to, Duration::from_secs(20)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(20))).ok()?;
    let from = phone.map_or(String::new(), |p| {
        format!("X-Phone: 10.9.{}.{}\r\n", p / 200, p % 200 + 1)
    });
    // HTTP/1.0: the answer comes in one piece and ends with the connection.
    let head = format!(
        "{call} HTTP/1.0\r\nHost: test\r\n{from}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(head.as_bytes()).ok()?;
    let mut all = Vec::new();
    s.read_to_end(&mut all).ok()?;
    let end = all.windows(4).position(|w| w == b"\r\n\r\n")?;
    let code = String::from_utf8_lossy(&all[..end])
        .split(' ')
        .nth(1)?
        .parse()
        .ok()?;
    Some((code, all.split_off(end + 4)))
}

fn run(to: SocketAddr) -> Vec<Check> {
    GAME.store(
        setting("game").parse().unwrap_or(1).clamp(1, games()),
        Ordering::Relaxed,
    );
    let mut out = ready();
    out.push(register(to));
    let (draws, drawn) = draw(to);
    out.extend(draws);
    out.push(export(to, &drawn));
    out
}

/// Things people forget: practice data still in the lists, registration closed, no Wi-Fi name.
fn ready() -> Vec<Check> {
    let mut out = Vec::new();
    let (mut tests, mut results) = (Vec::new(), Vec::new());
    for g in 1..=games() {
        let _in = in_game(g);
        let staff = people().iter().filter(|r| is_test(&r[1])).count();
        let gifts = prizes()
            .iter()
            .filter(|p| p[0].starts_with(TEST_PRIZE))
            .count();
        if staff + gifts > 0 {
            tests.push(format!("Game {g}: {staff} staff, {gifts} prizes"));
        }
        let won = read(WINNERS, 3).len() + read(HIST_WINNERS, 3).len();
        if won > 0 {
            results.push(format!("Game {g}: {won}"));
        }
    }
    if !tests.is_empty() {
        let d = format!(
            "{}. Before the event, select that game and click Remove test staff in Settings.",
            tests.join("; ")
        );
        out.push(check("warn", "Test staff or test prizes are still in", d));
    }
    if !results.is_empty() {
        let d = format!(
            "{}. If they are from practice, select that game and click Reset under the wheel.",
            results.join("; ")
        );
        out.push(check("warn", "Winners are already recorded", d));
    }
    if setting("ssid").is_empty() {
        let d = "Fill in Wi-Fi SSID in Settings, so staff can join by scanning.";
        out.push(check("warn", "No Wi-Fi name yet", d));
    }
    if !reg_open() {
        let d = "Staff cannot register now. Open it again before they scan.";
        out.push(check("warn", "Registration is closed", d));
    }
    if out.is_empty() {
        out.push(check("ok", "Lists and settings are ready", ""));
    }
    out
}

/// IDs that nobody in the current list has.
fn free_ids(n: usize) -> Vec<String> {
    let have: std::collections::HashSet<String> =
        people().into_iter().map(|r| r[1].clone()).collect();
    (0..)
        .map(|i| format!("ASWVN98{i:05}"))
        .filter(|id| !have.contains(id))
        .take(n)
        .collect()
}

fn register(to: SocketAddr) -> Check {
    let title = format!("{PHONES} phones register at the same time");
    let bad = |d: String| check("bad", &title, d);
    ask(to, None, "POST /registration", "action=open");
    let before = people().len();
    let ids = free_ids(PHONES + 1);
    let send = |phone: usize, id: &str| {
        let body = format!("id={id}&name=Test+{id}");
        let (_, b) = ask(to, Some(phone), "POST /submit", &body)?;
        Some(String::from_utf8_lossy(&b).contains("\"ok\":true"))
    };
    let slowest = std::thread::scope(|s| {
        let all: Vec<_> = ids[..PHONES]
            .iter()
            .enumerate()
            .map(|(i, id)| {
                s.spawn(move || {
                    let t = Instant::now();
                    let page = ask(to, Some(i), "GET /", "").is_some_and(|r| r.0 == 200);
                    (page && send(i, id) == Some(true)).then(|| t.elapsed())
                })
            })
            .collect();
        all.into_iter()
            .map(|h| h.join().ok().flatten())
            .collect::<Option<Vec<_>>>()
            .and_then(|v| v.into_iter().max())
    });
    let Some(slowest) = slowest else {
        return bad("Some registrations were not accepted.".into());
    };
    let list = people();
    let saved = ids[..PHONES].iter().all(|id| {
        let mut r = list.iter().filter(|r| r[1] == *id);
        r.next().is_some_and(|r| r[2] == format!("Test {id}")) && r.next().is_none()
    });
    if !saved || list.len() != before + PHONES {
        return bad("Some registrations were not saved correctly.".into());
    }
    if send(PHONES, &ids[0]) != Some(false) {
        return bad("The same Staff ID could register twice.".into());
    }
    if setting("one_device") != "off" && send(0, &ids[PHONES]) != Some(false) {
        return bad("One phone could register two Staff IDs.".into());
    }
    ask(to, None, "POST /registration", "action=close");
    if send(PHONES, &ids[PHONES]) != Some(false) {
        return bad("A phone could register while registration was closed.".into());
    }
    let d = format!(
        "All saved, the slowest took {:.1} s. Repeated IDs are refused.",
        slowest.as_secs_f32()
    );
    check("ok", &title, d)
}

/// Game, prize, value, staff ID, name.
type Drawn = [String; 5];

/// Draw every prize that is left, in every game.
fn draw(to: SocketAddr) -> (Vec<Check>, Vec<Drawn>) {
    let (mut out, mut drawn) = (Vec::new(), Vec::new());
    for g in 1..=games() {
        ask(to, None, "POST /game", &format!("game={g}"));
        let title = format!("Game {g} draw");
        let list = prizes();
        // The simulated phones above are not part of the real list.
        let real = people()
            .iter()
            .filter(|r| !r[2].starts_with("Test ASWVN98"))
            .count();
        if list.is_empty() {
            if real > 0 {
                out.push(check(
                    "warn",
                    &title,
                    format!("{real} staff but no prizes."),
                ));
            }
            continue;
        }
        let already = read(WINNERS, 3);
        let used = |p: &Row| already.iter().filter(|w| w[1] == p[0]).count();
        let left: Vec<usize> = list
            .iter()
            .map(|p| p[1].parse().unwrap_or(0usize).saturating_sub(used(p)))
            .collect();
        let total: usize = left.iter().sum();
        // Enough simulated staff for every prize, whoever has registered so far.
        let more = free_ids(total);
        let added = more
            .iter()
            .try_for_each(|id| append(PEOPLE, &[&now(), id, &format!("Test {id}"), ""]));
        match added
            .map_err(|e| e.to_string())
            .and_then(|()| draw_all(to, g, &list, &left, &already))
        {
            Err(e) => out.push(check("bad", &title, e)),
            Ok(_) if total == 0 => out.push(check(
                "warn",
                &title,
                "All prizes are already drawn. Click Reset to start again.",
            )),
            Ok(d) => {
                drawn.extend(d);
                let sum = format!("{total} prizes drawn in order, no one won twice.");
                out.push(if real > 0 && real < total {
                    let d = format!(
                        "{sum} Only {real} staff are in the list so far, fewer than the prizes."
                    );
                    check("warn", &title, d)
                } else {
                    let staff = if real == 0 {
                        " Staff list is still empty.".into()
                    } else {
                        format!(" {real} staff in the list.")
                    };
                    check("ok", &title, sum + &staff)
                });
            }
        }
    }
    if out.is_empty() {
        out.push(check("bad", "No prizes yet", "Add or import the prizes."));
    }
    (out, drawn)
}

fn draw_all(
    to: SocketAddr,
    g: u32,
    list: &[Row],
    left: &[usize],
    already: &[Row],
) -> Result<Vec<Drawn>, String> {
    let mut won: std::collections::HashSet<String> = already.iter().map(|w| w[2].clone()).collect();
    let mut out = Vec::new();
    for (p, n) in list.iter().zip(left) {
        for _ in 0..*n {
            let (code, b) = ask(to, None, "POST /draw", "prize=").ok_or("A spin got no answer.")?;
            let text = String::from_utf8_lossy(&b).into_owned();
            let c: Vec<&str> = text.split('\t').collect();
            if code != 200 || c.len() != 3 {
                return Err(format!("{}: {text}", p[0]));
            }
            if c[0] != p[0] {
                return Err(format!("Expected {}, but {} was drawn.", p[0], c[0]));
            }
            if !won.insert(c[1].to_string()) {
                return Err(format!("{} won twice.", c[1]));
            }
            out.push([
                format!("Game {g}"),
                p[0].clone(),
                p[2].clone(),
                c[1].into(),
                c[2].into(),
            ]);
        }
    }
    match ask(to, None, "POST /draw", "prize=") {
        Some((400, _)) => Ok(out),
        _ => Err("More winners than prizes could be drawn.".into()),
    }
}

fn export(to: SocketAddr, drawn: &[Drawn]) -> Check {
    let title = "Excel result file";
    let file = ask(to, None, "GET /export", "");
    if !file.is_some_and(|(code, b)| code == 200 && b.starts_with(b"PK") && b.len() > 1000) {
        return check("bad", title, "The file could not be made.");
    }
    if drawn.is_empty() {
        return check("ok", title, "The file is made. No new winners to compare.");
    }
    let rows = winner_rows(&(1..=games()).map(report).collect::<Vec<_>>());
    let missing = drawn
        .iter()
        .filter(|d| !rows.iter().any(|r| d.iter().all(|cell| r.contains(cell))))
        .count();
    if missing > 0 {
        let d = format!("{missing} winners are missing or have a wrong game, prize or name.");
        return check("bad", title, d);
    }
    let d = format!(
        "{} winners, each with the right game, prize and name.",
        drawn.len()
    );
    check("ok", title, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_only_the_data_text_files() {
        let root = std::env::temp_dir().join(format!("asw-copytest-{:016x}", random()));
        let (from, to) = (root.join("a"), root.join("b"));
        fs::create_dir_all(from.join(DATA_DIR)).unwrap();
        for n in [PEOPLE, BG, MUSIC, "asw-event-data.txt.20261207-093500.bak"] {
            fs::write(from.join(DATA_DIR).join(n), "inside").unwrap();
        }
        fs::write(from.join(PEOPLE), "loose").unwrap();
        fs::write(from.join(PRIZES), "loose").unwrap();
        copy_data(&from, &to).unwrap();
        let got = |n: &str| fs::read_to_string(to.join(DATA_DIR).join(n)).unwrap_or_default();
        assert_eq!(got(PEOPLE), "inside"); // the folder wins, as in the app
        assert_eq!(got(PRIZES), "loose");
        assert_eq!(got("asw-event-data.txt.20261207-093500.bak"), "inside");
        assert_eq!(got(BG) + &got(MUSIC), "");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reads_the_report() {
        let rows = parse("ok\tA\t\nbad\tB\twhy\nnoise\n");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1], check("bad", "B", "why"));
    }
}
