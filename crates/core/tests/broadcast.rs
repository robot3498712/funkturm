//! Against a pretend Icecast that can drop the line. The real one is tested by devtools/radio.sh.

use funkturm_core::{
    broadcast::{Broadcast, Kind, State, Station},
    server::Error,
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Log {
    /// Header lines and audio bytes of every source connection.
    sources: Vec<(Vec<String>, usize)>,
    titles: Vec<String>,
}

/// Drops the first source after 40 kB.
fn server() -> (u16, Arc<Mutex<Log>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let log = Arc::new(Mutex::new(Log::default()));
    let shared = log.clone();
    thread::spawn(move || {
        for socket in listener.incoming() {
            let (mut socket, log) = (socket.unwrap(), shared.clone());
            thread::spawn(move || {
                let mut reader = BufReader::new(socket.try_clone().unwrap());
                let mut head = Vec::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    head.push(line.trim_end().to_owned());
                }
                if head
                    .first()
                    .is_some_and(|l| l.starts_with("GET /status-json.xsl"))
                {
                    let _ = socket.write_all(
                        b"HTTP/1.0 200 OK\r\n\r\n{\"source\":{\"listeners\":3,\"listenurl\":\"http://x:1/dj\",}}",
                    );
                    return;
                }
                // source:right
                if !head
                    .iter()
                    .any(|l| l == "Authorization: Basic c291cmNlOnJpZ2h0")
                {
                    let _ = socket.write_all(b"HTTP/1.0 401 Unauthorized\r\n\r\n");
                    return;
                }
                if let Some(rest) = head[0].strip_prefix("GET /admin/metadata?") {
                    if rest.contains("mode=test") {
                        let _ = socket.write_all(b"HTTP/1.0 400 No such command\r\n\r\n");
                        return;
                    }
                    let song = rest.split("song=").nth(1).unwrap();
                    let song = song.split(' ').next().unwrap().to_owned();
                    log.lock().unwrap().titles.push(song);
                    let _ = socket.write_all(
                        b"HTTP/1.0 200 OK\r\n\r\n<iceresponse><return>1</return></iceresponse>",
                    );
                    return;
                }
                let index = {
                    let mut log = log.lock().unwrap();
                    log.sources.push((head, 0));
                    log.sources.len() - 1
                };
                socket.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").unwrap();
                let mut audio = [0; 4096];
                while let Ok(got @ 1..) = reader.read(&mut audio) {
                    let mut log = log.lock().unwrap();
                    log.sources[index].1 += got;
                    if index == 0 && log.sources[0].1 > 40_000 {
                        return;
                    }
                }
            });
        }
    });
    (port, log)
}

fn station(port: u16) -> Station {
    Station {
        host: "127.0.0.1".into(),
        port,
        show: "Nachtflug 🎧".into(),
        description: "123456".into(),
        kbps: 128,
        mount: "/dj".into(),
        ..Station::new(Kind::Icecast)
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "waited for {what}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn comes_back_after_a_lost_line_and_repeats_the_title() {
    let (port, log) = server();
    let title = Arc::new(Mutex::new("Björk - Jóga".to_owned()));
    let current = title.clone();
    let (broadcast, mut feed) = Broadcast::start(station(port), "right".into(), move || {
        Some(current.lock().unwrap().clone())
    });
    let mut play = |what: &str, done: &mut dyn FnMut() -> bool| {
        wait(what, || {
            // Four times real time keeps the test short.
            let _ = feed.push_partial_slice(&[[0.1; 2]; 1764]);
            done()
        });
    };
    play("the title", &mut || log.lock().unwrap().titles.len() == 1);
    *title.lock().unwrap() = "坂本龍一 - A & B".into();
    play("the drop", &mut || {
        matches!(broadcast.state(), State::Waiting { .. })
    });
    play("coming back", &mut || {
        let log = log.lock().unwrap();
        log.sources.len() == 2 && log.sources[1].1 > 30_000 && log.titles.len() >= 2
    });
    play("the listeners", &mut || broadcast.listeners() == Some(3));
    assert_eq!(broadcast.reconnects(), 1);
    assert!(matches!(broadcast.state(), State::OnAir { .. }));
    drop(broadcast);
    let log = log.lock().unwrap();
    assert_eq!(log.titles[0], "Bj%C3%B6rk%20%2D%20J%C3%B3ga");
    assert_eq!(
        log.titles.last().unwrap(),
        "%E5%9D%82%E6%9C%AC%E9%BE%8D%E4%B8%80%20%2D%20A%20%26%20B"
    );
    let head = &log.sources[1].0;
    for line in [
        "PUT /dj HTTP/1.1",
        "Ice-Name: Nachtflug 🎧",
        "Ice-Description: 123456",
        "Ice-Public: 0",
        "Ice-Bitrate: 128",
        "Content-Type: audio/mpeg",
    ] {
        assert!(head.iter().any(|l| l == line), "{line} in {head:?}");
    }
}

#[test]
fn a_wrong_password_is_not_tried_again() {
    let (port, log) = server();
    let (broadcast, _feed) = Broadcast::start(station(port), "wrong".into(), || None);
    wait("the refusal", || {
        matches!(broadcast.state(), State::Failed(_))
    });
    thread::sleep(Duration::from_millis(1500));
    assert!(log.lock().unwrap().sources.is_empty());
    assert_eq!(broadcast.reconnects(), 0);
}

#[test]
fn the_test_button_never_goes_on_air() {
    let (port, log) = server();
    let station = station(port);
    assert!(station.test("right").is_ok());
    assert!(matches!(station.test("wrong"), Err(Error::WrongPassword)));
    assert!(log.lock().unwrap().sources.is_empty());
    let away = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let gone = Station {
        port: away,
        ..station
    };
    assert!(matches!(gone.test("right"), Err(Error::Unreachable(_))));
}
