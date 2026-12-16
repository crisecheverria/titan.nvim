//! What the free model on this Mac works with besides Reminders, the
//! calendar and Word documents: files, a shell, opening things, and web
//! pages. With these it can make what it's asked for itself (a game, a
//! script, a page) instead of sending the person to Claude.
//!
//! Relative paths are in the work folder, ~/Benji, which is made on first
//! use; absolute ones (and ~/…) are where they say.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const WRITE: &str = "file_write";
pub const READ: &str = "file_read";
pub const LIST: &str = "file_list";
pub const SHELL: &str = "shell_run";
pub const OPEN: &str = "open";
pub const FETCH: &str = "web_fetch";
const NAMES: [&str; 6] = [WRITE, READ, LIST, SHELL, OPEN, FETCH];

/// How much of a tool's output goes back to the model.
const OUTPUT: usize = 30_000;

pub fn is_tool(name: &str) -> bool {
    NAMES.contains(&name)
}

/// The work folder: ~/Benji.
pub fn work_dir() -> PathBuf {
    crate::paths::home_dir().join("Benji")
}

/// `path` as the model gave it: ~ is home, relative is in the work folder.
pub fn resolve(path: &str) -> PathBuf {
    let path = path.trim();
    if path == "~" {
        crate::paths::home_dir()
    } else if let Some(rest) = path.strip_prefix("~/") {
        crate::paths::home_dir().join(rest)
    } else if Path::new(path).is_absolute() {
        PathBuf::from(path)
    } else {
        work_dir().join(path)
    }
}

/// What a call to one of these tools does, in a few words, for the card
/// to show while it runs: "Writing index.html". None for other tools.
pub fn step(name: &str, arguments: &Value) -> Option<String> {
    let text = |key: &str| arguments[key].as_str().unwrap_or_default().trim().to_string();
    // A path as a person reads it: the file's name, or the folder's.
    let short = |path: String| {
        let p = resolve(&path);
        if p == work_dir() { "your Benji folder".to_string() } else { p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(path) }
    };
    let clip = |t: String, n: usize| if t.chars().count() > n { format!("{}\u{2026}", t.chars().take(n - 1).collect::<String>()) } else { t };
    Some(match name {
        WRITE => format!("Writing {}", short(text("path"))),
        READ => format!("Reading {}", short(text("path"))),
        LIST => format!("Looking in {}", short(arguments["path"].as_str().unwrap_or(".").to_string())),
        SHELL => format!("Running {}", clip(text("command").lines().next().unwrap_or_default().to_string(), 48)),
        OPEN => format!("Opening {}", clip(short(text("target")), 48)),
        FETCH => {
            let url = text("url");
            let host = url.split("://").nth(1).unwrap_or(&url).split('/').next().unwrap_or_default().to_string();
            format!("Reading {}", if host.is_empty() { "a web page".into() } else { host })
        }
        _ => return None,
    })
}

/// The file a call wrote, when it's file_write and `said` is a success.
pub fn written(name: &str, arguments: &Value, said: &str) -> Option<PathBuf> {
    (name == WRITE && said.starts_with("Wrote ")).then(|| resolve(arguments["path"].as_str().unwrap_or_default()))
}

/// The tools, in OpenAI's function format.
pub fn tools() -> Vec<Value> {
    let f = |name: &str, description: &str, parameters: Value| json!({"type": "function", "function": {"name": name, "description": description, "parameters": parameters}});
    vec![
        f(WRITE, "Write a file, whole: make it (and its folders) or replace it. Relative paths are in the work folder ~/Benji.", json!({"type": "object", "properties": {
            "path": {"type": "string", "description": "The file: relative (in ~/Benji), ~/…, or absolute."},
            "content": {"type": "string", "description": "Everything the file holds."},
        }, "required": ["path", "content"]})),
        f(READ, "Read a text file, with its lines numbered.", json!({"type": "object", "properties": {
            "path": {"type": "string", "description": "The file: relative (in ~/Benji), ~/…, or absolute."},
            "from": {"type": "integer", "description": "The first line, 1 unless given."},
            "to": {"type": "integer", "description": "The last line."},
        }, "required": ["path"]})),
        f(LIST, "List a folder: its files and folders.", json!({"type": "object", "properties": {
            "path": {"type": "string", "description": "The folder: relative (in ~/Benji), ~/…, or absolute; ~/Benji unless given."},
        }})),
        f(SHELL, "Run a shell command (zsh, the user's own PATH) and get what it printed and its exit code: run scripts, \
build and test code, install packages, use git, curl, python, node and anything else on this Mac.", json!({"type": "object", "properties": {
            "command": {"type": "string", "description": "The command."},
            "folder": {"type": "string", "description": "Where it runs: relative (in ~/Benji), ~/…, or absolute; ~/Benji unless given."},
            "seconds": {"type": "integer", "description": "How long it may run, 120 unless given."},
        }, "required": ["command"]})),
        f(OPEN, "Open a file, folder or web address for the user, in the app macOS opens it with (a web page in the browser, \
an .html file too).", json!({"type": "object", "properties": {
            "target": {"type": "string", "description": "A path (relative is in ~/Benji) or a URL."},
        }, "required": ["target"]})),
        f(FETCH, "Get a web page or any URL: its text (HTML is turned into text unless raw), to look things up, read docs \
or check an API.", json!({"type": "object", "properties": {
            "url": {"type": "string", "description": "The URL."},
            "raw": {"type": "boolean", "description": "The answer as sent, HTML and all."},
        }, "required": ["url"]})),
    ]
}

/// What the model is told about these tools.
pub fn system() -> String {
    format!(
        "You can also work on this Mac like a developer, with file_write, file_read, file_list, shell_run, open and web_fetch: \
write code and files, run commands, look things up on the web, and open what you made for the user. Your work folder is {}; \
put each new project in a folder of its own there. When asked to build something (a game, a site, a script, an app), build \
it whole with the tools, check it works where you can, open it for the user, then say briefly what you made and where.",
        crate::paths::display(&work_dir().to_string_lossy())
    )
}

/// Runs a tool: its answer, as the model reads it.
pub fn call(name: &str, arguments: &Value) -> String {
    let text = |key: &str| arguments[key].as_str().unwrap_or_default();
    let result = match name {
        WRITE => write(text("path"), text("content")),
        READ => read(text("path"), arguments["from"].as_u64(), arguments["to"].as_u64()),
        LIST => list(arguments["path"].as_str().unwrap_or(".")),
        SHELL => shell(text("command"), arguments["folder"].as_str(), arguments["seconds"].as_u64().unwrap_or(120)),
        OPEN => open(text("target")),
        FETCH => fetch(text("url"), arguments["raw"].as_bool().unwrap_or(false)),
        _ => Err(format!("There is no tool {name}.")),
    };
    let said = result.unwrap_or_else(|why| format!("Failed: {why}"));
    crate::clip(&said, OUTPUT)
}

fn write(path: &str, content: &str) -> Result<String, String> {
    if path.trim().is_empty() {
        return Err("no path".into());
    }
    let file = resolve(path);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&file, content).map_err(|e| e.to_string())?;
    Ok(format!("Wrote {} ({} lines).", file.display(), content.lines().count()))
}

fn read(path: &str, from: Option<u64>, to: Option<u64>) -> Result<String, String> {
    let file = resolve(path);
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let from = from.unwrap_or(1).max(1) as usize;
    let to = to.map(|t| t as usize).unwrap_or(usize::MAX);
    let lines: Vec<String> = text.lines().enumerate().filter(|(i, _)| i + 1 >= from && i + 1 <= to).map(|(i, l)| format!("{:>5}\t{l}", i + 1)).collect();
    Ok(if lines.is_empty() { format!("{} has no lines there.", file.display()) } else { lines.join("\n") })
}

fn list(path: &str) -> Result<String, String> {
    let folder = resolve(path);
    if folder == work_dir() {
        let _ = std::fs::create_dir_all(&folder);
    }
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .map_err(|e| format!("{}: {e}", folder.display()))?
        .flatten()
        .map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if e.path().is_dir() { format!("{name}/") } else { name }
        })
        .collect();
    names.sort();
    Ok(if names.is_empty() { format!("{} is empty.", folder.display()) } else { format!("{}:\n{}", folder.display(), names.join("\n")) })
}

/// Runs `command` in a login shell, so it has the user's PATH (brew, node…).
fn shell(command: &str, folder: Option<&str>, seconds: u64) -> Result<String, String> {
    if command.trim().is_empty() {
        return Err("no command".into());
    }
    let dir = folder.map(resolve).unwrap_or_else(work_dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let mut child = Command::new(shell)
        .args(["-lc", command])
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    // Read both pipes on threads, so a command printing a lot never stalls.
    let pipe = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut out);
            }
            String::from_utf8_lossy(&out).to_string()
        })
    };
    let out = pipe(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = pipe(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let deadline = Instant::now() + Duration::from_secs(seconds.max(1));
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break Some(status);
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    let ended = match status {
        Some(s) => format!("Exit code {}.", s.code().unwrap_or(-1)),
        None => format!("Stopped after {seconds} seconds."),
    };
    let mut said = ended;
    if !out.trim().is_empty() {
        said.push_str(&format!("\nOutput:\n{}", tail(&out)));
    }
    if !err.trim().is_empty() {
        said.push_str(&format!("\nErrors:\n{}", tail(&err)));
    }
    Ok(said)
}

/// The end of long output, which is where what went wrong usually is.
fn tail(text: &str) -> String {
    let count = text.chars().count();
    if count <= OUTPUT / 2 {
        return text.trim_end().to_string();
    }
    format!("… {}", text.chars().skip(count - OUTPUT / 2).collect::<String>().trim_end())
}

fn open(target: &str) -> Result<String, String> {
    let target = target.trim();
    if target.is_empty() {
        return Err("nothing to open".into());
    }
    let what = if target.contains("://") { target.to_string() } else { resolve(target).to_string_lossy().to_string() };
    #[cfg(target_os = "macos")]
    let opener = "open";
    #[cfg(not(target_os = "macos"))]
    let opener = "xdg-open";
    let status = Command::new(opener).arg(&what).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map_err(|e| e.to_string())?;
    if status.success() { Ok(format!("Opened {what}.")) } else { Err(format!("{opener} couldn't open {what}")) }
}

fn fetch(url: &str, raw: bool) -> Result<String, String> {
    let url = url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("give a http:// or https:// URL".into());
    }
    let out = Command::new("curl")
        .args(["-sSL", "--max-time", "30", "-A", "Mozilla/5.0 (Macintosh) Benji", url])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let body = String::from_utf8_lossy(&out.stdout).to_string();
    Ok(if raw || !body.to_lowercase().contains("<html") { body } else { html_text(&body) })
}

/// A page's text: scripts, styles and tags gone, spaces squeezed.
pub fn html_text(html: &str) -> String {
    let drop = regex::Regex::new(r"(?is)<(script|style|noscript|svg|head)\b.*?</(script|style|noscript|svg|head)>").expect("pattern");
    let breaks = regex::Regex::new(r"(?i)<(br|/p|/div|/li|/h[1-6]|/tr|/section|/article)\s*/?>").expect("pattern");
    let tags = regex::Regex::new(r"(?s)<[^>]*>").expect("pattern");
    let blanks = regex::Regex::new(r"\n\s*\n+").expect("pattern");
    let text = drop.replace_all(html, " ");
    let text = breaks.replace_all(&text, "\n");
    let text = tags.replace_all(&text, " ");
    let text = text.replace("&nbsp;", " ").replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'");
    let lines: Vec<String> = text.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    blanks.replace_all(&lines.join("\n"), "\n\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_land_in_the_work_folder_unless_absolute() {
        assert_eq!(resolve("game/index.html"), work_dir().join("game/index.html"));
        assert_eq!(resolve("/tmp/x"), PathBuf::from("/tmp/x"));
        assert_eq!(resolve("~/x"), crate::paths::home_dir().join("x"));
    }

    #[test]
    fn files_and_the_shell_work() {
        let dir = std::env::temp_dir().join(format!("benji-free-tools-{}", std::process::id()));
        let file = dir.join("a/b.txt");
        let path = file.to_string_lossy().to_string();
        assert!(call(WRITE, &json!({"path": path, "content": "one\ntwo\n"})).starts_with("Wrote"));
        assert_eq!(call(READ, &json!({"path": path, "from": 2})), "2\ttwo");
        assert!(call(LIST, &json!({"path": dir.join("a").to_string_lossy()})).contains("b.txt"));
        let said = call(SHELL, &json!({"command": "cat b.txt; echo oops >&2; exit 3", "folder": dir.join("a").to_string_lossy()}));
        assert!(said.starts_with("Exit code 3.") && said.contains("one") && said.contains("oops"), "{said}");
        assert!(call(SHELL, &json!({"command": "sleep 5", "folder": dir.to_string_lossy(), "seconds": 1})).starts_with("Stopped after 1 seconds"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pages_become_text() {
        let html = "<html><head><title>x</title></head><body><script>var a=1;</script><h1>Three.js</h1><p>A &amp; B</p></body></html>";
        assert_eq!(html_text(html), "Three.js\nA & B");
        assert_eq!(tools().len(), NAMES.len());
    }

    #[test]
    fn steps_in_words() {
        let a = |v: serde_json::Value| v;
        assert_eq!(step(WRITE, &a(serde_json::json!({"path": "game/index.html"}))).unwrap(), "Writing index.html");
        assert_eq!(step(LIST, &a(serde_json::json!({}))).unwrap(), "Looking in your Benji folder");
        assert_eq!(step(SHELL, &a(serde_json::json!({"command": "npm install\nnpm run build"}))).unwrap(), "Running npm install");
        assert_eq!(step(FETCH, &a(serde_json::json!({"url": "https://threejs.org/docs/"}))).unwrap(), "Reading threejs.org");
        assert_eq!(step("calendar_events", &a(serde_json::json!({}))), None);
        assert_eq!(written(WRITE, &a(serde_json::json!({"path": "x.txt"})), "Wrote /x (1 lines)."), Some(work_dir().join("x.txt")));
        assert_eq!(written(WRITE, &a(serde_json::json!({"path": "x.txt"})), "Failed: no"), None);
    }
}
