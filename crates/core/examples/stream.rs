use funkturm_core::{
    RATE, Result,
    audio::{Bitrate, Mp3},
    decode::Decoder,
    server::{Protocol, Station, StreamInfo},
    tags::Tags,
};
use std::{
    env,
    io::Write,
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let mut field = || {
        args.next()
            .and_then(|v| v.into_string().ok())
            .ok_or("Usage: stream HOST PORT MOUNT|shoutcast NAME DESCRIPTION GENRE FILE...")
    };
    let host = field()?;
    let port = field()?.parse()?;
    let mount = field()?;
    let name = field()?;
    let description = field()?;
    let genre = field()?;
    let mut files = args.map(PathBuf::from).peekable();
    if files.peek().is_none() {
        return Err("Provide at least one audio file".into());
    }
    let password = env::var("FUNKTURM_PASSWORD")?;
    let protocol = if mount == "shoutcast" {
        Protocol::Shoutcast
    } else {
        Protocol::Icecast {
            user: "source",
            mount: &mount,
        }
    };
    let station = Station {
        host: &host,
        port,
        protocol,
        password: &password,
        tls: false,
    };
    let mut encoder = Mp3::new(Bitrate::Kbps192)?;
    let mut stream = station.open(&StreamInfo {
        name: &name,
        description: &description,
        genre: &genre,
        website: "",
        public: false,
        content_type: "audio/mpeg",
        kbps: 192,
    })?;
    let mut bytes = Vec::new();
    let mut frames = Vec::new();
    let mut count = 0u64;
    let start = Instant::now();
    thread::scope(|scope| -> Result<()> {
        let (tx, rx) = mpsc::channel::<String>();
        let worker = scope.spawn(|| {
            for song in rx {
                // OK2 precedes mount registration. Allow the first audio to reach the server.
                thread::sleep(Duration::from_millis(250));
                if let Err(error) = station.title(&song) {
                    eprintln!("Title update failed ({error})");
                }
            }
        });
        for file in files {
            let mut song = Some(Tags::read(&file).song());
            let mut decoder = Decoder::open(&file, 0)?;
            while decoder.next(&mut frames)? {
                for block in frames.chunks(1152) {
                    encoder.encode(block, &mut bytes)?;
                    stream.write_all(&bytes)?;
                    if !bytes.is_empty()
                        && let Some(title) = song.take()
                    {
                        tx.send(title)?;
                    }
                    count += block.len() as u64;
                    thread::sleep(
                        Duration::from_secs_f64(count as f64 / RATE as f64)
                            .saturating_sub(start.elapsed()),
                    );
                }
            }
        }
        stream.write_all(&encoder.finish()?)?;
        drop(tx);
        worker.join().expect("title worker panicked");
        Ok(())
    })
}
