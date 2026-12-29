//! 开着的界面和 MCP 服务之间的本机通道：MCP 服务是 AI 客户端另外启动的一个进程，要改界面里正在用的参数，得把请求送过去。
//!
//! 界面启动时在 127.0.0.1 上随便占一个端口，把端口和一串随机口令写进用户目录下的 `control.json`（[`info_file`]），退出时删掉；
//! MCP 服务读这个文件找到界面。一次连接一个请求：发一行 JSON（带口令），回一行 JSON。只在本机收，口令不对不理，
//! 所以别的用户、网页都改不了。请求在界面自己的线程里处理（[`Server::next`]），这里只管收发。

use serde_json::{json, Value};
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

/// 界面多久没处理就算没有响应（比如正开着选择文件的窗口）。
const PATIENCE: Duration = Duration::from_secs(5);
/// 一行最长多少字节。
const MAX_LINE: u64 = 1 << 20;

type Answer = Result<String, String>;

/// 一个等着界面处理的请求。
pub struct Request {
    pub body: Value,
    deadline: Instant,
    reply: Sender<Answer>,
}

impl Request {
    pub fn answer(self, a: Answer) {
        let _ = self.reply.send(a);
    }
}

/// 界面这一头。丢掉时删掉 `control.json`。
pub struct Server {
    requests: Receiver<Request>,
    file: PathBuf,
    token: String,
}

impl Server {
    /// 开始接受请求。`wake`：来了请求时叫醒界面。
    pub fn start(wake: impl Fn() + Send + 'static) -> std::io::Result<Server> {
        Self::start_at(info_file(), wake)
    }

    fn start_at(file: PathBuf, wake: impl Fn() + Send + 'static) -> std::io::Result<Server> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let token = token();
        write_private(&file, &json!({ "port": listener.local_addr()?.port(), "token": token }).to_string())?;
        let (tx, requests) = channel();
        let secret = token.clone();
        std::thread::Builder::new().name("control".into()).spawn(move || {
            for s in listener.incoming().flatten() {
                // 收发出错（对方断开、口令不对）只影响这一次
                let _ = serve_one(s, &secret, &tx, &wake);
            }
        })?;
        Ok(Server { requests, file, token })
    }

    /// 取下一个请求；对方已经不等了的跳过，免得它以为没成、过后却改了。
    pub fn next(&self) -> Option<Request> {
        self.requests.try_iter().find(|r| Instant::now() < r.deadline)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // 后来又开了一个界面时文件已经是它的了，不删
        if read_info(&self.file).is_ok_and(|(_, t)| t == self.token) {
            let _ = std::fs::remove_file(&self.file);
        }
    }
}

fn serve_one(s: TcpStream, token: &str, tx: &Sender<Request>, wake: &impl Fn()) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut line = String::new();
    BufReader::new((&s).take(MAX_LINE)).read_line(&mut line)?;
    let Ok(mut msg) = serde_json::from_str::<Value>(&line) else { return Ok(()) };
    if msg["token"].as_str() != Some(token) {
        return Ok(());
    }
    let (reply, answer) = channel();
    let sent = tx.send(Request { body: msg["body"].take(), deadline: Instant::now() + PATIENCE, reply });
    wake();
    let a = match sent {
        // 比期限多等一会儿：刚好在期限前开始处理的也等得到结果
        Ok(()) => answer.recv_timeout(PATIENCE + Duration::from_secs(1)).unwrap_or_else(|_| Err("auto-asmr 的界面没有响应（可能正开着选择文件的窗口），没有改动".into())),
        Err(_) => Err("auto-asmr 的界面正在退出".into()),
    };
    let mut out = match a {
        Ok(t) => json!({ "ok": t }),
        Err(e) => json!({ "error": e }),
    }
    .to_string();
    out.push('\n');
    (&s).write_all(out.as_bytes())
}

/// MCP 服务这一头：把请求交给开着的界面，等它处理完。
pub fn ask(body: Value) -> Answer {
    ask_at(&info_file(), body)
}

fn ask_at(file: &Path, body: Value) -> Answer {
    let closed = || "auto-asmr 的界面没有开着：这个工具调的是界面里正在用的参数，请先打开 auto-asmr（不带参数运行）。只是处理文件的话，用 convert_audio 或 generate_scene，参数写在它们的选项里".to_string();
    let (port, token) = read_info(file).map_err(|_| closed())?;
    // 界面上次没正常退出时文件会留下来，端口已经没人在听
    let s = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_secs(2)).map_err(|_| closed())?;
    let lost = |e: std::io::Error| format!("和 auto-asmr 的界面断开了：{e}");
    s.set_read_timeout(Some(PATIENCE + Duration::from_secs(5))).map_err(lost)?;
    (&s).write_all(format!("{}\n", json!({ "token": token, "body": body })).as_bytes()).map_err(lost)?;
    let mut line = String::new();
    BufReader::new((&s).take(MAX_LINE)).read_line(&mut line).map_err(lost)?;
    let v: Value = serde_json::from_str(&line).map_err(|_| closed())?;
    match (v["ok"].as_str(), v["error"].as_str()) {
        (Some(t), _) => Ok(t.to_string()),
        (_, Some(e)) => Err(e.to_string()),
        _ => Err(closed()),
    }
}

/// 记着端口和口令的文件。只用 AI 客户端启动 MCP 服务时一定会传的环境变量（`HOME` / `LOCALAPPDATA`），两头才找得到同一个。
fn info_file() -> PathBuf {
    let dir = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        dir("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        dir("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        dir("HOME").map(|h| h.join(".local/share"))
    };
    base.unwrap_or_else(std::env::temp_dir).join("auto-asmr").join("control.json")
}

fn read_info(file: &Path) -> Result<(u16, String), String> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let port = v["port"].as_u64().and_then(|p| u16::try_from(p).ok()).ok_or("没有端口")?;
    Ok((port, v["token"].as_str().ok_or("没有口令")?.to_string()))
}

/// 写成只有自己能读的文件（Windows 上用户目录本来就只有自己能读）。先写临时文件再改名，读的一方不会读到半截。
fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(&tmp)?.write_all(text.as_bytes())?;
    std::fs::rename(&tmp, file)
}

/// 128 位随机口令。标准库的哈希表用系统的随机数起种子，借它的，不另加依赖。
fn token() -> String {
    (0..2).map(|_| format!("{:016x}", std::collections::hash_map::RandomState::new().build_hasher().finish())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("auto-asmr-control-{}-{name}", std::process::id())).join("control.json")
    }

    /// 请求送到界面、结果送回来；口令不对的不理；界面退出后删掉文件，再问就说没开着。
    #[test]
    fn requests_reach_the_window_and_strangers_do_not() {
        let file = temp("ok");
        assert!(ask_at(&file, json!(1)).unwrap_err().contains("没有开着"));
        let woke = Arc::new(AtomicBool::new(false));
        let w = woke.clone();
        let server = Server::start_at(file.clone(), move || w.store(true, Ordering::SeqCst)).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let (stop, f) = (Arc::new(AtomicBool::new(false)), file.clone());
        let stopped = stop.clone();
        let window = std::thread::spawn(move || {
            while !stopped.load(Ordering::SeqCst) {
                if let Some(r) = server.next() {
                    let a = if r.body["bad"] == true { Err("不行".into()) } else { Ok(format!("收到\n{}", r.body["x"])) };
                    r.answer(a);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        assert_eq!(ask_at(&file, json!({ "x": 5 })), Ok("收到\n5".into()));
        assert_eq!(ask_at(&file, json!({ "bad": true })), Err("不行".into()));
        assert!(woke.load(Ordering::SeqCst));
        // 口令不对、不是 JSON（比如网页发来的 HTTP 请求）：什么都不回，之后照常工作
        let (port, _) = read_info(&file).unwrap();
        for junk in ["{\"token\":\"0\",\"body\":{\"x\":1}}\n", "POST / HTTP/1.1\r\n\r\n"] {
            let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            s.write_all(junk.as_bytes()).unwrap();
            let mut got = String::new();
            let _ = s.read_to_string(&mut got);
            assert_eq!(got, "");
        }
        assert_eq!(ask_at(&file, json!({ "x": 6 })), Ok("收到\n6".into()));
        stop.store(true, Ordering::SeqCst);
        window.join().unwrap();
        assert!(!f.exists());
        assert!(ask_at(&f, json!(1)).unwrap_err().contains("没有开着"));
        let _ = std::fs::remove_dir_all(f.parent().unwrap());
    }

    /// 又开了一个界面：文件归后开的，先开的退出时不删它。口令每次都不一样。
    #[test]
    fn the_latest_window_owns_the_file() {
        let file = temp("two");
        let a = Server::start_at(file.clone(), || {}).unwrap();
        let b = Server::start_at(file.clone(), || {}).unwrap();
        assert!(a.token != b.token && b.token.len() == 32);
        drop(a);
        assert_eq!(read_info(&file).unwrap().1, b.token);
        drop(b);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }
}
