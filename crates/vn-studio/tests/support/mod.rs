use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

/// Сервер, отвечающий по таблице «путь → (код, тело)». Запоминает, что у него спросили:
/// строку запроса, заголовки и тело.
pub fn serve(routes: Vec<(&'static str, u16, Vec<u8>)>) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Default::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(&stream);
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            let (mut headers, mut length) = (String::new(), 0usize);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
                headers.push_str(&line);
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let path = request.split_whitespace().nth(1).unwrap_or("").to_string();
            log.lock().unwrap().push((request.trim().to_string(), headers, String::from_utf8_lossy(&body).into_owned()));
            let (status, reply) = routes.iter().find(|(p, ..)| *p == path).map(|(_, s, b)| (*s, b.clone())).unwrap_or((404, b"{\"error\":\"not found\"}".to_vec()));
            let mut out = &stream;
            write!(out, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", reply.len()).unwrap();
            out.write_all(&reply).unwrap();
        }
    });
    (base, seen)
}

