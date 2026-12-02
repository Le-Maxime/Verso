//! Shrinks the Kindle framework's title bar while Verso runs, and puts it back.
//!
//! On firmware below 5.12.4 (Paperwhite 2, Basic 2014) the title bar is an X
//! window the framework (`cvm`) draws its clock into every minute, and pausing
//! `awesome` doesn't stop that. The launcher (`dist/kindle/verso/verso.sh`)
//! runs `shrink` before it pauses `awesome` and `restore` after it resumes it.
//! KOReader does the same with `wmctrl` (`platform/kindle/koreader.sh`), and
//! only below 5.12.4: on later firmware the UI could lock up on exit
//! (koreader#6117). These are the few X11 requests that takes, written out so
//! the binary stays static and small.
//!
//! ```text
//! verso-titlebar show            WxH+X+Y of the title bar
//! verso-titlebar shrink          prints its height, then makes it 1 px
//! verso-titlebar restore HEIGHT  sets the height back, retrying for 5 s
//! ```

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::thread::sleep;
use std::time::Duration;

/// Display :0. The Kindle's Xorg runs without `-auth`.
const SOCKET: &str = "/tmp/.X11-unix/X0";
/// In the window's name: `L:C_N:titleBar_ID:system_RC:true_KIWI:CVM`.
const TITLE_BAR: &[u8] = b":titleBar_ID:";
const WM_NAME: u32 = 39;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Err(e) = run(&args) {
        eprintln!("verso-titlebar: {e}");
        std::process::exit(1);
    }
}

fn run(args: &[&str]) -> io::Result<()> {
    let restore = match args {
        ["show"] | ["shrink"] => None,
        ["restore", h] => Some(h.parse::<u16>().map_err(|_| error(format!("not a height: {h}")))?),
        _ => return Err(error("usage: verso-titlebar show | shrink | restore HEIGHT")),
    };
    let stream = UnixStream::connect(SOCKET)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut x = X::connect(stream)?;
    let bar = x.title_bar()?;
    match (args[0], restore) {
        ("show", _) => {
            let g = x.geometry(bar)?;
            println!("{}x{}+{}+{}", g.width, g.height, g.x, g.y);
            Ok(())
        }
        ("shrink", _) => {
            // Printed first, so the launcher can put it back even if the wait fails.
            println!("{}", x.geometry(bar)?.height);
            x.resize(bar, 1, 4)
        }
        (_, Some(height)) => x.resize(bar, height, 20),
        _ => unreachable!(),
    }
}

#[derive(Debug, PartialEq)]
struct Geometry {
    x: i16,
    y: i16,
    width: u16,
    height: u16,
}

/// A connection to the X server, little-endian.
struct X<S> {
    s: S,
    root: u32,
}

impl<S: Read + Write> X<S> {
    fn connect(mut s: S) -> io::Result<Self> {
        // Byte order 'l', protocol 11.0, no authorization.
        s.write_all(&[b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0])?;
        let mut head = [0u8; 8];
        s.read_exact(&mut head)?;
        let mut data = vec![0; usize::from(u16le(&head[6..])) * 4];
        s.read_exact(&mut data)?;
        if head[0] != 1 {
            let reason = data.get(..usize::from(head[1])).unwrap_or_default();
            return Err(error(format!("the X server refused: {}", String::from_utf8_lossy(reason))));
        }
        // 32 fixed bytes, the vendor name padded to 4, 8 bytes per pixmap
        // format, then the first screen, which starts with its root window.
        if data.len() < 32 {
            return Err(error("short X setup reply"));
        }
        let vendor = usize::from(u16le(&data[16..]));
        let at = 32 + vendor.div_ceil(4) * 4 + 8 * usize::from(data[21]);
        let root = data.get(at..at + 4).map(u32le).ok_or_else(|| error("short X setup reply"))?;
        Ok(X { s, root })
    }

    /// Sends a request that has a reply and returns the reply.
    fn call(&mut self, opcode: u8, words: &[u32]) -> io::Result<Vec<u8>> {
        self.send(opcode, words)?;
        loop {
            let mut r = vec![0u8; 32];
            self.s.read_exact(&mut r)?;
            match r[0] {
                // An error, for this request or one before it without a reply.
                0 => return Err(error(format!("X error {} for request {}", r[1], r[10]))),
                1 => {
                    let more = u32le(&r[4..]) as usize * 4;
                    r.resize(32 + more, 0);
                    self.s.read_exact(&mut r[32..])?;
                    return Ok(r);
                }
                _ => {} // An event; none were asked for.
            }
        }
    }

    fn send(&mut self, opcode: u8, words: &[u32]) -> io::Result<()> {
        let mut req = vec![opcode, 0];
        req.extend_from_slice(&(words.len() as u16 + 1).to_le_bytes());
        for w in words {
            req.extend_from_slice(&w.to_le_bytes());
        }
        self.s.write_all(&req)
    }

    /// The root's child whose name has `TITLE_BAR` in it. Not reparented:
    /// awesome on the Kindle doesn't frame windows.
    fn title_bar(&mut self) -> io::Result<u32> {
        let tree = self.call(15, &[self.root])?; // QueryTree
        let n = usize::from(u16le(&tree[16..]));
        for w in tree[32..].as_chunks::<4>().0.iter().take(n).map(|c| u32::from_le_bytes(*c)) {
            // GetProperty WM_NAME, any type, up to 1 KiB.
            let p = self.call(20, &[w, WM_NAME, 0, 0, 256])?;
            let len = u32le(&p[16..]) as usize * usize::from(p[1] / 8);
            let name = p.get(32..32 + len).unwrap_or_default();
            if name.windows(TITLE_BAR.len()).any(|s| s == TITLE_BAR) {
                return Ok(w);
            }
        }
        Err(error("no title bar window"))
    }

    fn geometry(&mut self, w: u32) -> io::Result<Geometry> {
        let r = self.call(14, &[w])?; // GetGeometry
        Ok(Geometry {
            x: u16le(&r[12..]) as i16,
            y: u16le(&r[14..]) as i16,
            width: u16le(&r[16..]),
            height: u16le(&r[18..]),
        })
    }

    /// Asks for `height` up to `tries` times, 250 ms apart, until the window
    /// has it. `awesome` applies the change, and may be slow to.
    fn resize(&mut self, w: u32, height: u16, tries: u32) -> io::Result<()> {
        for _ in 0..tries {
            self.send(12, &[w, 0x8, u32::from(height)])?; // ConfigureWindow, height only
            for _ in 0..5 {
                if self.geometry(w)?.height == height {
                    return Ok(());
                }
                sleep(Duration::from_millis(50));
            }
        }
        Err(error(format!("the title bar's height didn't become {height}")))
    }
}

fn u16le(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn error(msg: impl Into<String>) -> io::Error {
    io::Error::other(msg.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An X server with a root window and two children: answers QueryTree,
    /// GetProperty (WM_NAME), GetGeometry and ConfigureWindow (height only).
    struct FakeX {
        sent: Vec<u8>,
        replies: Vec<u8>,
        names: [&'static [u8]; 2],
        height: u16,
    }

    const ROOT: u32 = 0x51;
    const BAR: u32 = 0x1200040;

    impl Write for FakeX {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.sent.extend_from_slice(buf);
            if self.sent.len() == 12 {
                // Setup: a 5-byte vendor name and two pixmap formats.
                let mut data = vec![0u8; 32];
                data[16] = 5;
                data[21] = 2;
                data.extend_from_slice(b"Kndl\0\0\0\0");
                data.extend_from_slice(&[0; 16]);
                data.extend_from_slice(&ROOT.to_le_bytes());
                data.extend_from_slice(&[0; 36]);
                self.replies.extend_from_slice(&[1, 0, 11, 0, 0, 0]);
                self.replies.extend_from_slice(&(data.len() as u16 / 4).to_le_bytes());
                self.replies.extend_from_slice(&data);
                return Ok(buf.len());
            }
            let req = &self.sent[12..];
            let window = u32le(&req[4..]);
            let mut r = vec![0u8; 32];
            r[0] = 1;
            match req[0] {
                15 => {
                    assert_eq!(window, ROOT);
                    r[16] = 2;
                    r.extend_from_slice(&0x1600001u32.to_le_bytes());
                    r.extend_from_slice(&BAR.to_le_bytes());
                }
                20 => {
                    let name = self.names[usize::from(window == BAR)];
                    r[1] = 8;
                    r[16..20].copy_from_slice(&(name.len() as u32).to_le_bytes());
                    r.extend_from_slice(name);
                    r.resize(32 + name.len().div_ceil(4) * 4, 0);
                }
                14 => {
                    r[16..18].copy_from_slice(&758u16.to_le_bytes());
                    r[18..20].copy_from_slice(&if window == BAR { self.height } else { 10 }.to_le_bytes());
                }
                12 => {
                    assert_eq!((window, u16le(&req[8..]), req.len()), (BAR, 0x8, 16), "only the bar's height changes");
                    self.height = u16le(&req[12..]);
                    r.clear();
                }
                op => panic!("unexpected request {op}"),
            }
            let more = (r.len().max(32) - 32) as u32 / 4;
            if !r.is_empty() {
                r[4..8].copy_from_slice(&more.to_le_bytes());
            }
            self.replies.extend_from_slice(&r);
            self.sent.truncate(12);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for FakeX {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = buf.len().min(self.replies.len());
            buf[..n].copy_from_slice(&self.replies[..n]);
            self.replies.drain(..n);
            Ok(n)
        }
    }

    #[test]
    fn finds_the_title_bar_by_name_and_changes_only_its_height() {
        let fake = FakeX {
            sent: Vec::new(),
            replies: Vec::new(),
            names: [b"kfxreader", b"L:C_N:titleBar_ID:system_RC:true_KIWI:CVM"],
            height: 41,
        };
        let mut x = X::connect(fake).unwrap();
        let bar = x.title_bar().unwrap();
        assert_eq!(bar, BAR);
        x.resize(bar, 1, 1).unwrap();
        assert_eq!(x.geometry(bar).unwrap(), Geometry { x: 0, y: 0, width: 758, height: 1 });
        x.resize(bar, 41, 1).unwrap();
        assert_eq!(x.s.height, 41);
    }

    #[test]
    fn rejects_short_setup_reply_without_panicking() {
        struct ShortX(io::Cursor<Vec<u8>>);
        impl Write for ShortX {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        impl Read for ShortX {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.0.read(buf)
            }
        }
        for words in [0u16, 4, 5] {
            let mut reply = vec![1, 0, 11, 0, 0, 0];
            reply.extend_from_slice(&words.to_le_bytes());
            reply.resize(8 + usize::from(words) * 4, 0);
            assert!(X::connect(ShortX(io::Cursor::new(reply))).is_err());
        }
    }
}
