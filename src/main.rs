// ASW Event: phones on the same Wi-Fi scan a QR code and submit Staff ID + name.
// The admin page (QR, list, Excel export) only answers on this computer.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::PathBuf;
use tiny_http::{Header, Method, Request, Response, Server};

const PORT: u16 = 8090;

fn data_file() -> PathBuf {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_default();
    dir.join("asw-event-data.txt")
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
    let path = req.url().split('?').next().unwrap_or("").to_string();
    match (req.method(), path.as_str()) {
        (Method::Get, "/") => req.respond(html(&FORM.replace("{CSS}", CSS))),
        (Method::Post, "/submit") => {
            let mut body = String::new();
            req.as_reader().take(4096).read_to_string(&mut body)?;
            let f = |k| field(&body, k).map(|v| clean(&v)).unwrap_or_default();
            let (id, name) = (staff_id(&f("id")).unwrap_or_default(), f("name"));
            if is_duplicate(&rows(), &id) {
                return req.respond(html(&page(
                    "Đã có thông tin",
                    &format!(
                        "Staff ID {} đã được ghi nhận trước đó, không cần nhập lại.",
                        esc(&id)
                    ),
                    false,
                )));
            }
            if id.is_empty() || name.is_empty() {
                return req.respond(html(&page(
                    "Thiếu thông tin",
                    "Vui lòng nhập đủ Họ và tên và số Staff ID (ít nhất 3 chữ số, VD: 083).",
                    true,
                )));
            }
            let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(data_file())?;
            writeln!(file, "{time}\t{id}\t{name}")?;
            req.respond(html(&page(
                "Đã ghi nhận",
                &format!("Cảm ơn {}! ({})", esc(&name), esc(&id)),
                false,
            )))
        }
        (Method::Get, "/admin") if local => req.respond(html(&admin_page())),
        (Method::Get, "/export") if local => {
            let bytes = xlsx(&rows()).map_err(std::io::Error::other)?;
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
    (3..=10)
        .contains(&digits.len())
        .then_some(())
        .filter(|_| digits.bytes().all(|b| b.is_ascii_digit()))
        .map(|_| format!("ASWVN{digits}"))
}

/// Staff ID is unique: the first entry wins, later ones are dropped.
fn is_duplicate(rows: &[[String; 3]], id: &str) -> bool {
    rows.iter().any(|r| r[1] == id)
}

fn rows() -> Vec<[String; 3]> {
    let mut seen = std::collections::HashSet::new();
    fs::read_to_string(data_file())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut p = l.splitn(3, '\t').map(str::to_string);
            Some([p.next()?, p.next()?, p.next()?])
        })
        // Older data may hold repeats: keep the first entry per Staff ID.
        .filter(|r| seen.insert(r[1].clone()))
        .collect()
}

fn xlsx(rows: &[[String; 3]]) -> Result<Vec<u8>, rust_xlsxwriter::XlsxError> {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    let bold = rust_xlsxwriter::Format::new().set_bold();
    for (c, h) in ["STT", "Thời gian", "Staff ID", "Họ và tên"]
        .iter()
        .enumerate()
    {
        ws.write_string_with_format(0, c as u16, *h, &bold)?;
    }
    for (r, row) in rows.iter().enumerate() {
        let r = r as u32 + 1;
        ws.write_number(r, 0, r as f64)?;
        for (c, v) in row.iter().enumerate() {
            // write_string: text stays text, never runs as a formula.
            ws.write_string(r, c as u16 + 1, v)?;
        }
    }
    ws.set_column_width(1, 20)?;
    ws.set_column_width(2, 14)?;
    ws.set_column_width(3, 32)?;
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
                .min_dimensions(280, 280)
                .build()
        })
        .unwrap_or_default();
    let rows = rows();
    let list: String = rows
        .iter()
        .rev()
        .map(|[t, i, n]| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td></tr>",
                esc(t),
                esc(i),
                esc(n)
            )
        })
        .collect();
    ADMIN
        .replace("{CSS}", CSS)
        .replace("{QR}", &qr)
        .replace("{URL}", &url)
        .replace("{COUNT}", &rows.len().to_string())
        .replace("{ROWS}", &list)
}

fn page(title: &str, msg: &str, back: bool) -> String {
    let link = if back {
        "<p><a href=\"/\">Quay lại</a></p>"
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

/// One line, no tabs, bounded length: keeps the data file one record per line.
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

const CSS: &str = ".sid{display:flex;align-items:center;border:1px solid #c5cad3;border-radius:8px;background:#fff}.sid span{padding:0 4px 0 12px;font-weight:700;font-size:1rem}.sid input{border:0;padding-left:0;outline:none;background:transparent}.sid:focus-within{outline:2px solid #1f6feb}body{font-family:system-ui,sans-serif;margin:0;background:#f5f6f8;color:#1b1f24}main{max-width:560px;margin:0 auto;padding:24px 16px}h1{font-size:1.4rem}label{display:block;margin:16px 0 6px;font-weight:600}input{width:100%;box-sizing:border-box;padding:12px;font-size:1rem;border:1px solid #c5cad3;border-radius:8px}button,.btn{display:inline-block;margin:16px 8px 0 0;padding:12px 20px;font-size:1rem;border:0;border-radius:8px;background:#1f6feb;color:#fff;text-decoration:none;cursor:pointer}table{width:100%;border-collapse:collapse;margin-top:12px;background:#fff}td,th{padding:8px;border-bottom:1px solid #e3e6ea;text-align:left}.note{background:#fff7d6;border:1px solid #e9d27a;padding:12px;border-radius:8px}.btn.alt{background:#57606a}.qr{background:#fff;padding:16px;border-radius:12px;text-align:center;margin-top:12px}.qr svg{max-width:100%;height:auto}";

const FORM: &str = concat!(
    "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>ASW Event</title><style>",
    "{CSS}",
    "</style><main><h1>ASW Event</h1><p>Nhập thông tin</p><form method=post action=/submit>",
    "<label for=id>Staff ID</label><div class=sid><span>ASWVN</span><input id=id name=id required minlength=3 maxlength=10 pattern=\"[0-9]{3,10}\" inputmode=numeric placeholder=\"083\" autocomplete=off title=\"Chỉ nhập số, ít nhất 3 chữ số\"></div>",
    "<label for=name>Họ và tên</label><input id=name name=name required maxlength=80 autocomplete=name>",
    "<button>Gửi</button></form></main>"
);

const ADMIN: &str = concat!(
    "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>ASW Event</title><style>",
    "{CSS}",
    "</style><main><h1>ASW Event</h1><h2>Quét mã để nhập thông tin</h2>",
    "<p class=note><b>Lưu ý:</b> hãy kết nối điện thoại vào <b>cùng mạng Wi-Fi</b> với máy tính này, rồi mở Camera và quét mã QR bên dưới.</p>",
    "<div class=qr>{QR}<p>{URL}</p></div>",
    "<a class=btn href=/export>Export Excel</a><a class=\"btn alt\" href=/admin>Làm mới</a>",
    "<h2>Đã nhận: {COUNT}</h2><table><tr><th>Thời gian</th><th>Staff ID</th><th>Họ và tên</th></tr>{ROWS}</table></main>"
);

#[cfg(test)]
mod tests {
    use super::*;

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
    fn duplicate_staff_id() {
        let rows = vec![["t".into(), "ASWVN083".into(), "A".into()]];
        assert!(is_duplicate(&rows, "ASWVN083"));
        assert!(!is_duplicate(&rows, "ASWVN084"));
    }

    #[test]
    fn xlsx_builds() {
        let rows = vec![["t".into(), "ASWVN083".into(), "=1+1".into()]];
        assert!(xlsx(&rows).unwrap().starts_with(b"PK"));
    }
}
