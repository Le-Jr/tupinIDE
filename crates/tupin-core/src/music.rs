//! Spotify pelo D-Bus (MPRIS): sem login, sem chave, só com o app aberto.
//! Uma thread dorme até o player avisar que algo mudou.

use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art: String,
    pub length: Duration,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Repeat {
    #[default]
    Off,
    Track,
    All,
}

impl Repeat {
    pub fn next(self) -> Self {
        match self {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::Track,
            Repeat::Track => Repeat::Off,
        }
    }
}

#[derive(Clone, Debug)]
pub struct State {
    pub track: Track,
    pub playing: bool,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Posição no instante `at`.
    pub position: Duration,
    pub at: Instant,
}

impl State {
    /// Posição estimada agora, sem perguntar ao player.
    pub fn now(&self) -> Duration {
        let p = if self.playing { self.position + self.at.elapsed() } else { self.position };
        if self.track.length.is_zero() { p } else { p.min(self.track.length) }
    }
}

#[derive(Clone, Debug)]
pub enum Cmd {
    PlayPause,
    Next,
    Previous,
    Seek(Duration),
    Volume(f32),
    Shuffle(bool),
    Repeat(Repeat),
}

/// Capas vêm só do CDN do Spotify, por HTTPS.
pub fn is_art(url: &str) -> bool {
    url.strip_prefix("https://")
        .and_then(|r| r.split('/').next())
        .is_some_and(|h| h == "i.scdn.co" || h.ends_with(".scdn.co") || h.ends_with(".spotifycdn.com"))
}

/// Baixa a capa. Bloqueia; chame fora da thread da interface.
pub fn fetch_art(url: &str) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(is_art(url), "endereço de capa inesperado");
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .max_redirects(0)
        .build()
        .new_agent();
    Ok(agent.get(url).call()?.body_mut().with_config().limit(8_000_000).read_to_vec()?)
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::collections::HashMap;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use zbus::blocking::{Connection, MessageIterator, Proxy, fdo::DBusProxy};
    use zbus::zvariant::{ObjectPath, OwnedValue, Value};

    const NAME: &str = "org.mpris.MediaPlayer2.spotify";
    const PATH: &str = "/org/mpris/MediaPlayer2";
    const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
    const PROPS: &str = "org.freedesktop.DBus.Properties";

    pub struct Music {
        tx: Sender<Cmd>,
    }

    impl Music {
        /// `on_state` recebe `None` quando o Spotify está fechado.
        pub fn start(on_state: impl Fn(Option<State>) + Send + 'static) -> Music {
            let (tx, rx) = channel();
            std::thread::Builder::new()
                .name("mpris".into())
                .spawn(move || {
                    if let Err(e) = listen(&on_state, rx) {
                        eprintln!("tupin: música indisponível: {e}");
                        on_state(None);
                    }
                })
                .ok();
            Music { tx }
        }

        /// Não conversa com ninguém; os comandos são descartados.
        pub fn start_detached() -> Music {
            Music { tx: channel().0 }
        }

        pub fn send(&self, cmd: Cmd) {
            let _ = self.tx.send(cmd);
        }
    }

    fn listen(on_state: &dyn Fn(Option<State>), rx: Receiver<Cmd>) -> zbus::Result<()> {
        let conn = Connection::session()?;
        let bus = DBusProxy::new(&conn)?;
        for rule in [
            format!("type='signal',sender='{NAME}',path='{PATH}'"),
            format!("type='signal',member='NameOwnerChanged',arg0='{NAME}'"),
        ] {
            bus.add_match_rule(rule.as_str().try_into()?)?;
        }
        let messages = MessageIterator::from(&conn);
        let writer = conn.clone();
        std::thread::Builder::new()
            .name("mpris-cmd".into())
            .spawn(move || {
                while let Ok(c) = rx.recv() {
                    if let Err(e) = run(&writer, c) {
                        eprintln!("tupin: spotify: {e}");
                    }
                }
            })
            .ok();
        on_state(read(&conn));
        for m in messages {
            let m = m?;
            let h = m.header();
            let ours = h.path().is_some_and(|p| p.as_str() == PATH)
                || h.member().is_some_and(|m| m.as_str() == "NameOwnerChanged");
            if m.message_type() == zbus::message::Type::Signal && ours {
                on_state(read(&conn));
            }
        }
        Ok(())
    }

    fn read(conn: &Connection) -> Option<State> {
        // sem dono não há o que ler, e perguntar não deve abrir o Spotify
        let bus = DBusProxy::new(conn).ok()?;
        if !bus.name_has_owner(NAME.try_into().ok()?).ok()? {
            return None;
        }
        let at = Instant::now();
        let p = Proxy::new(conn, NAME, PATH, PROPS).ok()?;
        let all: HashMap<String, OwnedValue> = p.call("GetAll", &(PLAYER,)).ok()?;
        Some(parse(&all, at))
    }

    fn text(v: &Value) -> String {
        match v {
            Value::Value(v) => text(v),
            Value::Str(s) => s.to_string(),
            Value::ObjectPath(p) => p.to_string(),
            Value::Array(a) => a.iter().map(text).collect::<Vec<_>>().join(", "),
            _ => String::new(),
        }
    }

    fn number(v: &Value) -> f64 {
        match v {
            Value::Value(v) => number(v),
            Value::I64(n) => *n as f64,
            Value::U64(n) => *n as f64,
            Value::I32(n) => *n as f64,
            Value::U32(n) => *n as f64,
            Value::F64(n) => *n,
            _ => 0.,
        }
    }

    pub(super) fn parse(all: &HashMap<String, OwnedValue>, at: Instant) -> State {
        let get = |k: &str| all.get(k).map(|v| &**v);
        let micros = |n: f64| Duration::from_micros(n.max(0.) as u64);
        let mut track = Track::default();
        let mut meta = get("Metadata");
        while let Some(Value::Value(v)) = meta {
            meta = Some(v);
        }
        if let Some(Value::Dict(d)) = meta {
            for (k, v) in d.iter() {
                match text(k).as_str() {
                    "mpris:trackid" => track.id = text(v),
                    "mpris:length" => track.length = micros(number(v)),
                    "mpris:artUrl" => track.art = text(v),
                    "xesam:title" => track.title = text(v),
                    "xesam:artist" => track.artist = text(v),
                    "xesam:album" => track.album = text(v),
                    _ => {}
                }
            }
        }
        State {
            track,
            playing: get("PlaybackStatus").map(text).as_deref() == Some("Playing"),
            volume: get("Volume").map_or(1., number) as f32,
            shuffle: matches!(get("Shuffle"), Some(Value::Bool(true))),
            repeat: match get("LoopStatus").map(text).as_deref() {
                Some("Track") => Repeat::Track,
                Some("Playlist") => Repeat::All,
                _ => Repeat::Off,
            },
            position: get("Position").map_or(Duration::ZERO, |v| micros(number(v))),
            at,
        }
    }

    fn run(conn: &Connection, cmd: Cmd) -> zbus::Result<()> {
        let p = Proxy::new(conn, NAME, PATH, PLAYER)?;
        match cmd {
            Cmd::PlayPause => p.call_method("PlayPause", &()).map(drop),
            Cmd::Next => p.call_method("Next", &()).map(drop),
            Cmd::Previous => p.call_method("Previous", &()).map(drop),
            Cmd::Volume(v) => Ok(p.set_property("Volume", v.clamp(0., 1.) as f64)?),
            Cmd::Shuffle(on) => Ok(p.set_property("Shuffle", on)?),
            Cmd::Repeat(r) => {
                let s = match r {
                    Repeat::Off => "None",
                    Repeat::Track => "Track",
                    Repeat::All => "Playlist",
                };
                Ok(p.set_property("LoopStatus", s)?)
            }
            Cmd::Seek(to) => {
                let Some(s) = read(conn) else { return Ok(()) };
                let id = ObjectPath::try_from(s.track.id.as_str())?;
                p.call_method("SetPosition", &(id, to.as_micros() as i64)).map(drop)
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn parses_spotify_metadata() {
            let mut meta: HashMap<&str, Value> = HashMap::new();
            meta.insert("mpris:trackid", "/com/spotify/track/x".into());
            meta.insert("mpris:length", 366_213_000u64.into());
            meta.insert("xesam:artist", vec!["Muse", "Outro"].into());
            meta.insert("xesam:title", "Knights".into());
            let own = |v: Value| OwnedValue::try_from(v).unwrap();
            let all = HashMap::from([
                ("Metadata".to_string(), own(meta.into())),
                ("PlaybackStatus".into(), own("Playing".into())),
                ("LoopStatus".into(), own("Playlist".into())),
                ("Position".into(), own(37_000_000i64.into())),
                ("Volume".into(), own(0.5f64.into())),
            ]);
            let s = parse(&all, Instant::now());
            assert_eq!((s.track.artist.as_str(), s.track.title.as_str()), ("Muse, Outro", "Knights"));
            assert_eq!(s.track.length, Duration::from_micros(366_213_000));
            assert!(s.playing && s.repeat == Repeat::All && s.now() >= Duration::from_secs(37));
        }

        /// Só lê o estado; não muda a música de ninguém.
        #[test]
        #[ignore = "precisa do Spotify aberto"]
        fn live_read() {
            let s = read(&Connection::session().unwrap()).expect("Spotify fechado");
            assert!(!s.track.title.is_empty());
            assert!(fetch_art(&s.track.art).unwrap().len() > 1000);
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::*;

    /// MPRIS só existe no Linux.
    pub struct Music;

    impl Music {
        pub fn start(on_state: impl Fn(Option<State>) + Send + 'static) -> Music {
            on_state(None);
            Music
        }
        pub fn start_detached() -> Music {
            Music
        }
        pub fn send(&self, _: Cmd) {}
    }
}

pub use imp::Music;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn art_only_from_spotify() {
        assert!(is_art("https://i.scdn.co/image/ab"));
        for bad in ["http://i.scdn.co/a", "https://evil.com/i.scdn.co", "file:///etc/passwd", "https://i.scdn.co.evil.com/"] {
            assert!(!is_art(bad), "{bad}");
        }
    }
}
