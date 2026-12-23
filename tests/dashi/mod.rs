//! What an applet talks to: a shell as Dashi's is over its socket, and mirin's
//! host at the other end of `tests/ui/piped-host.sh`.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use super::host::{Json, read};
use super::koji::{koji, scratch};

const PATIENCE: Duration = Duration::from_secs(20);

pub struct Applet {
    dir: PathBuf,
    child: Child,
    shells: UnixListener,
    hosts: TcpListener,
}

impl Applet {
    /// Starts it with no shell there to answer yet: only the socket.
    pub fn start(file: &str, name: &str, sanitize: bool) -> Applet {
        let dir = scratch(name);
        let program = dir.join("applet");
        let mut args = vec!["build", file, "-o", program.to_str().unwrap()];
        if sanitize {
            args.push("--sanitize");
        }
        let built = koji(&args);
        assert!(built.ok, "{}", built.err);
        let shells = UnixListener::bind(dir.join("bar")).unwrap();
        let hosts = TcpListener::bind("127.0.0.1:0").unwrap();
        shells.set_nonblocking(true).unwrap();
        hosts.set_nonblocking(true).unwrap();
        let child = Command::new(&program)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .env("DASHI_APPLETS_SOCKET", dir.join("bar"))
            .env("DASHI_METAL_HOST", "tests/ui/piped-host.sh")
            .env("KOJI_TEST_PORT", hosts.local_addr().unwrap().port().to_string())
            .spawn()
            .unwrap();
        Applet { dir, child, shells, hosts }
    }

    pub fn shell(&mut self) -> Line<UnixStream> {
        let stream = self.wait("shell", |it| it.shells.accept().ok()).0;
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        Line { from: BufReader::new(stream) }
    }

    /// The next one that was started, whether or not it shows something yet.
    pub fn host(&mut self) -> Line<TcpStream> {
        let stream = self.wait("host", |it| it.hosts.accept().ok()).0;
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        let mut host = Line { from: BufReader::new(stream) };
        host.say(r#"{"type":"protocol","nodeId":"root","patches":1,"rebase":true}"#);
        host
    }

    fn wait<T>(&mut self, what: &str, mut look: impl FnMut(&Applet) -> Option<T>) -> T {
        let since = Instant::now();
        loop {
            if let Some(there) = look(self) {
                return there;
            }
            if let Some(end) = self.child.try_wait().unwrap() {
                panic!("the applet ended before there was a {what}: {end}");
            }
            assert!(since.elapsed() < PATIENCE, "it never came to a {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Drop for Applet {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// One end of a conversation, a line at a time.
pub struct Line<S: Read> {
    from: BufReader<S>,
}

impl<S: Read + Write> Line<S> {
    pub fn hear(&mut self) -> Json {
        let mut line = String::new();
        let size = self.from.read_line(&mut line).expect("it said nothing");
        assert!(size > 0, "it hung up");
        read(line.trim_end())
    }

    /// What it says next of this `kind`, past all else.
    pub fn next(&mut self, kind: &str) -> Json {
        loop {
            let line = self.hear();
            if line.at("type") == kind {
                return line;
            }
        }
    }

    pub fn say(&mut self, line: &str) {
        writeln!(self.from.get_mut(), "{line}").unwrap();
    }

    /// Nothing more comes, and the other end is closed: abruptly, if it was
    /// stopped before it read all that was said to it.
    pub fn ends(&mut self) {
        let mut rest = String::new();
        let end = self.from.read_to_string(&mut rest).map_err(|why| why.kind());
        assert!(rest.is_empty(), "it went on: {rest}");
        assert!(matches!(end, Ok(0) | Err(ErrorKind::ConnectionReset)), "{end:?}");
    }
}
