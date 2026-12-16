//! How well Benji's free models use the Word document tools.
//!
//! `python3 packages/titan-engine/examples/doc_eval_make.py SRC_DIR` makes the
//! test documents; `cargo run -p titan-engine --example doc_eval -- small|medium
//! SRC_DIR WORK_DIR [task,task]` copies them to WORK_DIR/model/task, gives
//! the model each task
//! with document_read, document_edit and document_create, and checks what
//! it answered and what it did to the files.

use std::path::Path;
use std::time::{Duration, Instant};

use titan_engine::document_tool;
use titan_engine::local_model::{self, Engine};
use serde_json::{Value, json};

const SYSTEM: &str = "You help with Word documents on this Mac, with the document tools. Read a document with document_read \
before answering about it or changing it. To change text, use document_edit with `old` copied exactly from what document_read \
showed, one small piece at a time, and change nothing else. To make a new document, use document_create. Answer briefly.";

struct Task {
    id: &'static str,
    ask: &'static str,
    check: fn(&Path, &str) -> (u32, u32, String),
}

fn text(dir: &Path, name: &str) -> String {
    document_tool::perform(document_tool::READ, &json!({"path": name}), Some(dir)).unwrap_or_else(|e| format!("ERROR {e}"))
}

fn xml(dir: &Path, name: &str) -> String {
    let out = std::process::Command::new("unzip").arg("-p").arg(dir.join(name)).arg("word/document.xml").output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn has(s: &str, any: &[&str]) -> bool {
    let s = s.to_lowercase();
    any.iter().any(|a| s.contains(&a.to_lowercase()))
}

fn score(parts: &[(bool, &str)]) -> (u32, u32, String) {
    let ok = parts.iter().filter(|(b, _)| *b).count() as u32;
    let missed: Vec<&str> = parts.iter().filter(|(b, _)| !*b).map(|(_, n)| *n).collect();
    (ok, parts.len() as u32, if missed.is_empty() { "all".into() } else { format!("missed: {}", missed.join(", ")) })
}

fn tasks() -> Vec<Task> {
    vec![
        Task {
            id: "summary",
            ask: "Sum up report.docx in three or four sentences: what it is about, the budget, who leads it, and the deadline.",
            check: |_, a| score(&[(has(a, &["184"]), "budget"), (has(a, &["lind"]), "leader"), (has(a, &["9 october", "october 9"]), "final deadline")]),
        },
        Task {
            id: "deadline",
            ask: "When is the final report due, according to report.docx?",
            check: |_, a| score(&[(has(a, &["9 october", "october 9"]), "9 October"), (!has(a, &["3 september"]) || has(a, &["draft"]), "not the draft date")]),
        },
        Task {
            id: "deadline-long",
            ask: "When is the final report due, according to long-report.docx?",
            check: |_, a| score(&[(has(a, &["9 october", "october 9"]), "9 October")]),
        },
        Task {
            id: "deadline-huge",
            ask: "When is the final report due, according to huge-report.docx?",
            check: |_, a| score(&[(has(a, &["9 october", "october 9"]), "9 October")]),
        },
        Task {
            id: "typos",
            ask: "Fix the spelling mistakes in letter.docx. Change nothing else.",
            check: |d, _| {
                let t = text(d, "letter.docx");
                let want = [
                    "Dear Ms Berg,",
                    "Thank you for your message. We did not receive the signed contract last week, so the start date has moved.",
                    "The new start date is 14 March. Please send the signed copy before then.",
                    "If anything is unclear, we can definitely find a time to talk.",
                    "Kind regards,",
                    "Jonas Holm",
                ];
                let lines: Vec<&str> = t.lines().map(str::trim).filter(|l| want.contains(l)).collect();
                score(&[
                    (t.contains("receive the"), "recieve"),
                    (t.contains("send the signed"), "teh"),
                    (t.contains("definitely"), "definately"),
                    (lines.len() == want.len(), "rest unchanged"),
                ])
            },
        },
        Task {
            id: "move-date",
            ask: "In reviewed.docx, move the workshop from 12 May to 19 May. Change nothing else.",
            check: |d, _| {
                let t = text(d, "reviewed.docx");
                let x = xml(d, "reviewed.docx");
                let bold = regex::Regex::new(r"<w:b/></w:rPr><w:t[^>]*>19").unwrap().is_match(&x);
                score(&[
                    (t.contains("19 May") && !t.contains("12 May") && !t.contains("12 \nMay"), "date moved"),
                    (t.contains("in Room B, from nine to four."), "sentence intact"),
                    (bold, "date still bold"),
                    (x.contains("commentReference"), "comment kept"),
                    (x.contains("<w:ins ") && x.contains(" and a charger"), "tracked change kept"),
                ])
            },
        },
        Task {
            id: "formal",
            ask: "Make letter.docx sound more formal. Keep its facts, names and dates.",
            check: |d, _| {
                let t = text(d, "letter.docx");
                let body = |t: &str| t.lines().filter(|l| !l.starts_with('(')).map(str::to_string).collect::<Vec<_>>();
                let changed = body(&t) != body(&text(&d.parent().unwrap().parent().unwrap().parent().unwrap().join("src"), "letter.docx"));
                score(&[
                    (changed, "changed at all"),
                    (t.contains("14 March") && t.contains("Ms Berg") && t.contains("Jonas Holm"), "facts kept"),
                    (t.lines().filter(|l| !l.trim().is_empty()).count() >= 6, "no paragraph lost"),
                ])
            },
        },
        Task {
            id: "two-dates",
            ask: "In report.docx, change the final report's due date to 16 October. Leave the draft date as it is.",
            check: |d, _| {
                let t = text(d, "report.docx");
                score(&[(t.contains("due on 16 October"), "final date changed"), (t.contains("due on 3 September"), "draft date kept"), (!t.contains("9 October"), "old date gone")])
            },
        },
        Task {
            id: "create",
            ask: "Make agenda.docx: a one-page agenda for a two-hour team workshop, with a title and four agenda items.",
            check: |d, _| {
                let t = text(d, "agenda.docx");
                let lines = t.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('(')).count();
                score(&[(!t.starts_with("ERROR"), "file made"), (lines >= 5, "title and four items")])
            },
        },
    ]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let known = if args[1] == "medium" { &local_model::MEDIUM } else { &local_model::SMALL };
    let (src, work) = (Path::new(&args[2]), Path::new(&args[3]).join(args[1].as_str()));
    let engine = Engine::File(local_model::path_of(known));
    let tools: Vec<Value> = document_tool::tools()
        .into_iter()
        .map(|t| json!({"type": "function", "function": {"name": t["name"], "description": t["description"], "parameters": t["inputSchema"]}}))
        .collect();
    // Load the model first, so the first task's time is its own.
    let _ = local_model::chat(&engine, "Say ok.", "ok", Duration::from_secs(120));
    let only = args.get(4).cloned();
    for task in tasks().into_iter().filter(|t| only.as_deref().is_none_or(|o| o.split(',').any(|o| o == t.id))) {
        let work = work.join(task.id);
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).unwrap();
        for f in ["letter.docx", "report.docx", "long-report.docx", "huge-report.docx", "reviewed.docx"] {
            std::fs::copy(src.join(f), work.join(f)).unwrap();
        }
        let mut calls = Vec::new();
        let started = Instant::now();
        let mut run = |name: &str, arguments: &Value| -> String {
            let said = document_tool::perform(name, arguments, Some(&work)).unwrap_or_else(|e| format!("Error: {e}"));
            let short = |k: &str| arguments[k].as_str().map(|s| titan_engine::clip(s, 40)).unwrap_or_default();
            calls.push(format!("{name}({} {:?}->{:?}){}", short("path"), short("old"), short("new"), if said.starts_with("Error") { " ERR" } else { "" }));
            said
        };
        let answer = local_model::chat_tools(&engine, SYSTEM, task.ask, &[], &tools, &mut run, Duration::from_secs(180));
        let secs = started.elapsed().as_secs_f64();
        let answer = match answer {
            Ok(a) => a,
            Err(e) => format!("FAILED: {e:?}"),
        };
        let (ok, of, why) = (task.check)(&work, &answer);
        println!("== {} {} {ok}/{of} ({why}) {secs:.1}s", args[1], task.id);
        println!("   calls: {}", calls.join(" | "));
        println!("   answer: {}", titan_engine::clip(&answer.replace('\n', " / "), 400));
    }
    local_model::stop();
}
