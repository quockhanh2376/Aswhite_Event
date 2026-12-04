// ASW Event: phones on the same Wi-Fi scan a QR code and submit Staff ID + name.
// The admin page (QR, list, prizes, lucky draw, Excel export) only answers on this computer.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::fs::{self, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::path::PathBuf;
use tiny_http::{Header, Method, Request, Response, Server};

const PORT: u16 = 8090;
const PEOPLE: &str = "asw-event-data.txt"; // time, staff id, name
const PRIZES: &str = "asw-event-prizes.txt"; // prize, quantity, value
const WINNERS: &str = "asw-event-winners.txt"; // time, prize, staff id
const ABSENT: &str = "asw-event-absent.txt"; // time, prize, staff id (skipped winners)

type Row = Vec<String>;

fn path(file: &str) -> PathBuf {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_default();
    dir.join(file)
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

fn append(file: &str, fields: &[&str]) -> std::io::Result<()> {
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path(file))?;
    writeln!(f, "{}", fields.join("\t"))
}

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn main() {
    let admin = format!("http://127.0.0.1:{PORT}/admin");
    let server = match Server::http(("0.0.0.0", PORT)) {
        Ok(s) => s,
        // Port busy: most likely already running, so just show its page.
        Err(_) => return open(&admin),
    };
    open(&admin);
    for req in server.incoming_requests() {
        let _ = handle(req);
    }
}

fn open(url: &str) {
    #[cfg(windows)]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    #[cfg(not(windows))]
    println!("{url}");
}

fn handle(mut req: Request) -> std::io::Result<()> {
    let local = req.remote_addr().is_some_and(|a| a.ip().is_loopback());
    let url = req.url().split('?').next().unwrap_or("").to_string();
    let mut body = String::new();
    if *req.method() == Method::Post {
        req.as_reader().take(4096).read_to_string(&mut body)?;
    }
    let f = |k| field(&body, k).map(|v| clean(&v)).unwrap_or_default();
    match (req.method(), url.as_str()) {
        (Method::Get, "/") => req.respond(html(&FORM.replace("{CSS}", CSS))),
        (Method::Post, "/submit") => {
            let (id, name) = (staff_id(&f("id")).unwrap_or_default(), f("name"));
            if id.is_empty() || name.is_empty() {
                return req.respond(html(&page(
                    "Missing information",
                    "Please enter your full name and Staff ID number (at least 3 digits, e.g. 083).",
                    true,
                )));
            }
            if people().iter().any(|r| r[1] == id) {
                return req.respond(html(&page(
                    "Already registered",
                    &format!(
                        "Staff ID {} is already registered. No need to submit again.",
                        esc(&id)
                    ),
                    false,
                )));
            }
            append(PEOPLE, &[&now(), &id, &name])?;
            req.respond(html(&page(
                "Registered",
                &format!("Thank you, {}! ({})", esc(&name), esc(&id)),
                false,
            )))
        }
        (Method::Get, "/admin") if local => req.respond(html(&admin_page())),
        (Method::Post, "/prize") if local => {
            let (name, value) = (f("name"), f("value"));
            let qty = f("qty").parse::<u32>().unwrap_or(0);
            if !name.is_empty() && qty > 0 && !read(PRIZES, 3).iter().any(|p| p[0] == name) {
                append(PRIZES, &[&name, &qty.to_string(), &value])?;
            }
            req.respond(Response::empty(303).with_header(hdr("Location", "/admin#draw")))
        }
        (Method::Post, "/draw") if local => {
            let prize = f("prize");
            let winners = read(WINNERS, 3);
            let absent = read(ABSENT, 3);
            let present: Vec<Row> = people()
                .into_iter()
                .filter(|r| !absent.iter().any(|a| a[2] == r[1]))
                .collect();
            match pick(
                &present,
                &read(PRIZES, 3),
                &winners,
                &prize,
                f("repeat") == "on",
                random(),
            ) {
                Ok(p) => {
                    append(WINNERS, &[&now(), &prize, &p[1]])?;
                    req.respond(Response::from_string(format!("{}\t{}", p[1], p[2])))
                }
                Err(e) => req.respond(Response::from_string(e).with_status_code(400)),
            }
        }
        (Method::Post, "/skip") if local => {
            // Winner not present: undo the win and keep them out of later draws.
            let (prize, id) = (f("prize"), f("id"));
            let mut winners = read(WINNERS, 3);
            if let Some(i) = winners.iter().position(|w| w[1] == prize && w[2] == id) {
                winners.remove(i);
                let text: String = winners.iter().map(|w| w.join("\t") + "\n").collect();
                fs::write(path(WINNERS), text)?;
                append(ABSENT, &[&now(), &prize, &id])?;
            }
            req.respond(Response::empty(204))
        }
        (Method::Get, "/export") if local => {
            let bytes = xlsx(
                &people(),
                &read(PRIZES, 3),
                &read(WINNERS, 3),
                &read(ABSENT, 3),
            )
            .map_err(std::io::Error::other)?;
            let name = chrono::Local::now().format("ASW-Event-%Y%m%d-%H%M.xlsx");
            req.respond(
                Response::from_data(bytes)
                    .with_header(hdr(
                        "Content-Type",
                        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                    ))
                    .with_header(hdr(
                        "Content-Disposition",
                        &format!("attachment; filename=\"{name}\""),
                    )),
            )
        }
        _ => req.respond(Response::from_string("Not found").with_status_code(404)),
    }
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
    let mut seen = std::collections::HashSet::new();
    read(PEOPLE, 3)
        .into_iter()
        .filter(|r| seen.insert(r[1].clone()))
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

/// Picks a random participant for `prize`. Nobody wins the same prize twice;
/// with `repeat` off, anyone who already won any prize is left out.
fn pick<'a>(
    people: &'a [Row],
    prizes: &[Row],
    winners: &[Row],
    prize: &str,
    repeat: bool,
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
        .filter(|r| {
            !winners
                .iter()
                .any(|w| w[2] == r[1] && (!repeat || w[1] == prize))
        })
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

/// Prize names this Staff ID won, for the list highlight and the Excel Note column.
fn won(winners: &[Row], id: &str) -> Vec<String> {
    winners
        .iter()
        .filter(|w| w[2] == id)
        .map(|w| w[1].clone())
        .collect()
}

fn xlsx(
    people: &[Row],
    prizes: &[Row],
    winners: &[Row],
    absent: &[Row],
) -> Result<Vec<u8>, rust_xlsxwriter::XlsxError> {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let bold = rust_xlsxwriter::Format::new().set_bold();
    // write_string everywhere: text stays text, never runs as a formula.
    let ws = wb.add_worksheet().set_name("Participants")?;
    for (c, h) in ["No.", "Time", "Staff ID", "Full Name", "Note"]
        .iter()
        .enumerate()
    {
        ws.write_string_with_format(0, c as u16, *h, &bold)?;
    }
    for (i, r) in people.iter().enumerate() {
        let row = i as u32 + 1;
        ws.write_number(row, 0, row as f64)?;
        for (c, v) in r.iter().enumerate() {
            ws.write_string(row, c as u16 + 1, v)?;
        }
        let n = note(winners, absent, &r[1]);
        if !n.is_empty() {
            ws.write_string(row, 4, n)?;
        }
    }
    for (c, w) in [6, 20, 14, 32, 40].iter().enumerate() {
        ws.set_column_width(c as u16, *w)?;
    }
    let ws = wb.add_worksheet().set_name("Winners")?;
    for (c, h) in ["Prize", "Value", "Staff ID", "Full Name", "Draw Time"]
        .iter()
        .enumerate()
    {
        ws.write_string_with_format(0, c as u16, *h, &bold)?;
    }
    for (i, w) in winners.iter().enumerate() {
        let row = i as u32 + 1;
        let value = prizes.iter().find(|p| p[0] == w[1]).map_or("", |p| &p[2]);
        let name = people.iter().find(|p| p[1] == w[2]).map_or("", |p| &p[2]);
        for (c, v) in [&w[1], value, &w[2], name, &w[0]].iter().enumerate() {
            ws.write_string(row, c as u16, *v)?;
        }
    }
    for (c, w) in [24, 16, 14, 32, 20].iter().enumerate() {
        ws.set_column_width(c as u16, *w)?;
    }
    wb.save_to_buffer()
}

fn admin_page() -> String {
    let ip = local_ip_address::local_ip()
        .map(|i| i.to_string())
        .unwrap_or_else(|_| "?".into());
    let url = format!("http://{ip}:{PORT}/");
    let qr = qrcode::QrCode::new(&url)
        .map(|c| {
            c.render::<qrcode::render::svg::Color>()
                .min_dimensions(260, 260)
                .build()
        })
        .unwrap_or_default();
    let (people, prizes, winners) = (people(), read(PRIZES, 3), read(WINNERS, 3));
    let absent = read(ABSENT, 3);
    let list: String = people
        .iter()
        .rev()
        .map(|r| {
            let w = won(&winners, &r[1]);
            let badges: String = w
                .iter()
                .map(|p| format!("<span class=badge>{}</span>", esc(p)))
                .collect();
            let away = absent.iter().any(|a| a[2] == r[1]);
            let badges = if away {
                badges + "<span class=\"badge away\">Absent</span>"
            } else {
                badges
            };
            let cls = if away {
                " class=away"
            } else if w.is_empty() {
                ""
            } else {
                " class=win"
            };
            format!(
                "<tr{cls}><td>{}</td><td class=n>{}</td><td>{}</td><td>{badges}</td></tr>",
                esc(&r[1]),
                esc(&r[2]),
                r[0].get(11..16).unwrap_or(""),
            )
        })
        .collect();
    let prize_rows: String = prizes
        .iter()
        .map(|p| {
            let names: Vec<String> = winners
                .iter()
                .filter(|w| w[1] == p[0])
                .map(|w| {
                    let n = people.iter().find(|r| r[1] == w[2]).map_or("", |r| &r[2]);
                    format!("{} ({})", esc(n), esc(&w[2]))
                })
                .collect();
            format!(
                "<tr><td><b>{}</b></td><td>{}</td><td>{}/{}</td><td>{}</td></tr>",
                esc(&p[0]),
                esc(&p[2]),
                names.len(),
                esc(&p[1]),
                names.join("<br>")
            )
        })
        .collect();
    let options: String = prizes
        .iter()
        .map(|p| format!("<option>{}</option>", esc(&p[0])))
        .collect();
    ADMIN
        .replace("{CSS}", CSS)
        .replace("{QR}", &qr)
        .replace("{URL}", &url)
        .replace("{COUNT}", &people.len().to_string())
        .replace("{ROWS}", &list)
        .replace("{PRIZES}", &prize_rows)
        .replace("{OPTIONS}", &options)
}

fn page(title: &str, msg: &str, back: bool) -> String {
    let link = if back {
        "<p><a href=\"/\">Back</a></p>"
    } else {
        ""
    };
    format!("<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>{title}</title><style>{CSS}</style><main><h1>{title}</h1><p>{msg}</p>{link}</main>")
}

fn html(s: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(s).with_header(hdr("Content-Type", "text/html; charset=utf-8"))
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

/// One line, no tabs, bounded length: keeps the data files one record per line.
fn clean(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(80)
        .collect()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

const CSS: &str = "[hidden]{display:none!important}body{font-family:system-ui,sans-serif;margin:0;background:#f5f6f8;color:#1b1f24}main{max-width:560px;margin:0 auto;padding:24px 16px}main.wide{max-width:1200px;padding-top:12px}h1{font-size:1.4rem}h2{font-size:1.15rem;margin:0 0 8px}label{display:block;margin:16px 0 6px;font-weight:600}input,select{width:100%;box-sizing:border-box;padding:12px;font-size:1rem;border:1px solid #c5cad3;border-radius:8px;background:#fff}.sid{display:flex;align-items:center;border:1px solid #c5cad3;border-radius:8px;background:#fff}.sid span{padding:0 4px 0 12px;font-weight:700;font-size:1rem}.sid input{border:0;padding-left:0;outline:none;background:transparent}.sid:focus-within{outline:2px solid #1f6feb}button,.btn{display:inline-block;margin:16px 8px 0 0;padding:12px 20px;font-size:1rem;border:0;border-radius:8px;background:#1f6feb;color:#fff;text-decoration:none;cursor:pointer}.btn.alt{background:#57606a}table{width:100%;border-collapse:collapse;background:#fff}td,th{padding:8px;border-bottom:1px solid #e3e6ea;text-align:left;vertical-align:top}.note{background:#fff7d6;border:1px solid #e9d27a;padding:12px;border-radius:8px}.card{background:#fff;border-radius:12px;padding:16px}.qr{text-align:center}.qr svg{width:80%;height:auto}.grid{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1.4fr);gap:16px;margin-top:16px}.scroll{max-height:520px;overflow:auto}tr.win td{background:#fff1c2}tr.away td{color:#8c959f;text-decoration:line-through}tr.away .badge{text-decoration:none}.badge.away{background:#8c959f}.badge{display:inline-block;background:#d4a106;color:#fff;border-radius:999px;padding:2px 8px;margin:2px;font-size:.8rem}.row{display:flex;gap:8px;flex-wrap:wrap;align-items:end}.row>*{flex:1;min-width:120px}.check{display:flex;gap:8px;align-items:center;font-weight:400}.check input{width:auto}#show{font-size:2.2rem;font-weight:800;text-align:center;padding:28px 8px;margin-top:16px;border-radius:12px;background:#1b1f24;color:#fff;min-height:1.2em}#show.done{background:#d4a106}#spin{font-size:1.3rem;padding:16px 40px}@media(max-width:800px){.grid{grid-template-columns:1fr}}";

const FORM: &str = concat!(
    "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>ASW Event</title><style>",
    "{CSS}",
    "</style><main><h1>ASW Event</h1><p>Please enter your information</p><form method=post action=/submit>",
    "<label for=id>Staff ID</label><div class=sid><span>ASWVN</span><input id=id name=id required minlength=3 maxlength=10 pattern=\"[0-9]{3,10}\" inputmode=numeric placeholder=\"083\" autocomplete=off title=\"Numbers only, at least 3 digits\"></div>",
    "<label for=name>Full Name</label><input id=name name=name required maxlength=80 autocomplete=name>",
    "<button>Submit</button></form></main>"
);

const ADMIN: &str = concat!(
    "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>ASW Event</title><style>",
    "{CSS}",
    "</style><main class=wide><div class=grid style=margin-top:0><section class=card><h2>ASW Event · Scan to register</h2>",
    "<p class=note><b>Note:</b> connect your phone to the <b>same Wi-Fi</b> as this computer, then open the camera and scan the QR code below.</p>",
    "<div class=qr>{QR}<p>{URL}</p></div></section>",
    "<section class=card><a class=btn style=margin-top:0 href=/export>Export Excel</a><a class=\"btn alt\" style=margin-top:0 href=/admin>Refresh</a><h2 style=margin-top:16px>Registered: {COUNT}</h2><div class=scroll><table id=list><tr><th>Staff ID</th><th>Full Name</th><th>Time</th><th>Prize</th></tr>{ROWS}</table></div></section></div>",
    "<div class=grid id=draw><section class=card><h2>Prizes</h2>",
    "<form method=post action=/prize class=row><label>Prize<input name=name required maxlength=60 placeholder=\"e.g. First Prize\"></label>",
    "<label>Value<input name=value maxlength=60 placeholder=\"e.g. iPhone\"></label>",
    "<label>Quantity<input name=qty type=number min=1 value=1 required></label><button>Add prize</button></form>",
    "<table style=margin-top:12px><tr><th>Prize</th><th>Value</th><th>Drawn</th><th>Winners</th></tr>{PRIZES}</table></section>",
    "<section class=card><h2>Lucky Draw</h2><div class=row><label>Prize<select id=prize>{OPTIONS}</select></label></div>",
    "<label class=check><input type=checkbox id=repeat> Previous winners can win again</label>",
    "<button id=spin>Spin</button><button id=skip class=\"btn alt\" hidden>Skip (absent)</button><div id=show>Ready</div></section></div></main>",
    "<script>",
    "const show=document.getElementById('show'),spin=document.getElementById('spin');",
    "spin.onclick=async()=>{const names=[...document.querySelectorAll('#list tr:not(.away) td.n')].map(t=>t.textContent);",
    "if(!names.length){show.textContent='No participants yet';return}",
    "spin.disabled=true;show.className='';",
    "const body=new URLSearchParams({prize:document.getElementById('prize').value,repeat:document.getElementById('repeat').checked?'on':''});",
    "const res=fetch('/draw',{method:'POST',body});",
    "let d=40;while(d<380){show.textContent=names[Math.floor(Math.random()*names.length)];await new Promise(r=>setTimeout(r,d));d*=1.12}",
    "const r=await res,t=await r.text();",
    "if(!r.ok){show.textContent=t;spin.disabled=false;return}",
    "const [id,name]=t.split('\\t');show.className='done';show.textContent='\\u{1F389} '+name+' ('+id+')';",
    "spin.textContent='Next';spin.disabled=false;spin.onclick=()=>location.reload();",
    "const skip=document.getElementById('skip');skip.hidden=false;skip.onclick=async()=>{skip.disabled=true;",
    "await fetch('/skip',{method:'POST',body:new URLSearchParams({prize:body.get('prize'),id})});location.reload()}};",
    "</script>"
);

#[cfg(test)]
mod tests {
    use super::*;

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
    fn draw_rules() {
        let people = vec![row("t", "A1", "Ann"), row("t", "B2", "Bob")];
        let prizes = vec![row("First", "1", "TV"), row("Second", "2", "Bag")];
        let won_a = vec![row("t", "Second", "A1")];
        // Without repeat, A1 (already a winner) is never picked.
        for r in 0..4 {
            assert_eq!(
                pick(&people, &prizes, &won_a, "First", false, r).unwrap()[1],
                "B2"
            );
        }
        // With repeat, A1 can win another prize, but not the same one again.
        assert_eq!(
            pick(&people, &prizes, &won_a, "First", true, 0).unwrap()[1],
            "A1"
        );
        assert_eq!(
            pick(&people, &prizes, &won_a, "Second", true, 0).unwrap()[1],
            "B2"
        );
        // Quantity used up, unknown prize.
        let full = vec![row("t", "First", "A1")];
        assert!(pick(&people, &prizes, &full, "First", true, 0).is_err());
        assert!(pick(&people, &prizes, &[], "Nope", true, 0).is_err());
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
        assert!(xlsx(&people, &prizes, &winners, &[])
            .unwrap()
            .starts_with(b"PK"));
    }
}
