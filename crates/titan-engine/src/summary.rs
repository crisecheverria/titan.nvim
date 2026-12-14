//! Summarize: a short summary of a mail (or any text) or of a document, by
//! the free model on this Mac only (`brain.rs`). Mail and documents are
//! private: there is no Claude for them.

use std::time::Duration;

/// What the model is told.
pub const SYSTEM: &str = "You summarize an email for its busy reader. Reply in English, plain text, no headings and no markdown, in one or two lines:
1. What it is about, in one sentence, with its dates, times, places and amounts.
2. Only if the sender needs the reader to do something: \"Asks you to\" and what, with its deadline. Leave this line out when nothing is needed, when the email says no action is needed, or when it's only something the reader could do.
Never add anything that isn't in the email, and keep each time's meaning: a proposed time is not a deadline. Don't greet, don't sign, don't say \"This email\".

Example. Email: \"Hi, the review moves to Monday 9:00. Can you bring the report? Lunch after, if you like.\" Summary:
The review moves to Monday at 9:00, with an optional lunch after.
Asks you to bring the report.";

/// The most text given to the model: its context is 4096 tokens, and the
/// top of a mail is its newest part.
pub const LIMIT_CHARS: usize = 20_000;

/// Long enough for a first answer while the model loads.
pub const TIMEOUT: Duration = Duration::from_secs(45);

/// What the model is told for a document (a Word file selected in Finder).
pub const DOCUMENT_SYSTEM: &str = "You summarize a document for its busy reader. Reply in English, plain text, no headings and no markdown, in two to four lines:
1. What the document is and its main point, in one sentence.
2. Its key facts: dates, deadlines, amounts, names and decisions, as the document gives them.
3. Only if the document asks its reader, by name or as \"you\", to do something: \"Asks you to\" and what, with its deadline. Leave this line out for reports, notes and plans that only describe what others will do.
Never add anything that isn't in the document, and keep each date's meaning: a draft date is not the final deadline. Don't say \"This document\".

Example. Document: a project report saying the pilot ran at four sites, cost 90,000 euros, and the board decides in May. Summary:
A report on the pilot at four sites, which cost 90,000 euros.
The board decides on the next step in May.";

/// The most of a document given to the model: about 8,000 tokens of its
/// 16,384, leaving room for the instructions and the answer.
pub const DOCUMENT_LIMIT_CHARS: usize = 30_000;

/// A mail, or text selected in any app.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mail {
    pub subject: String,
    pub from: String,
    pub body: String,
}

/// The text the model is given: the headers, then the body without the
/// quoted history (lines starting with `>`, and everything after a
/// "On … wrote:" line), cut to `LIMIT_CHARS`.
pub fn prompt(mail: &Mail) -> String {
    let mut body = String::new();
    for line in mail.body.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('>') {
            continue;
        }
        // The start of the quoted history in most mail apps.
        if (trimmed.starts_with("On ") && trimmed.ends_with("wrote:"))
            || trimmed.starts_with("-----Original Message-----")
            || (trimmed.starts_with("From:") && !body.trim().is_empty() && body.contains('\n'))
        {
            break;
        }
        body.push_str(line.trim_end());
        body.push('\n');
    }
    let mut head = String::new();
    if !mail.subject.trim().is_empty() {
        head.push_str(&format!("Subject: {}\n", mail.subject.trim()));
    }
    if !mail.from.trim().is_empty() {
        head.push_str(&format!("From: {}\n", mail.from.trim()));
    }
    let text = format!("{head}\n{}", collapse(&body));
    let text = text.trim();
    if text.chars().count() <= LIMIT_CHARS { text.to_string() } else { format!("{} …", text.chars().take(LIMIT_CHARS).collect::<String>()) }
}

/// Runs of blank lines as one.
fn collapse(text: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for line in text.lines() {
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim().to_string()
}

/// Summarizes `mail` with the model file `model`. Blocks.
pub fn run(model: &crate::local_model::Engine, mail: &Mail) -> Result<String, String> {
    if mail.body.trim().is_empty() {
        return Err("There's no text to summarize.".into());
    }
    if !model.ready() {
        return Err("Summarize needs the free model on this Mac: download it in Settings › Fix my English.".into());
    }
    let answer = crate::local_model::chat(model, SYSTEM, &prompt(mail), TIMEOUT).map_err(|why| why.to_string())?;
    Ok(tidy(&answer))
}

/// Summarizes document `name`, whose text is `text`, with `model`: the
/// first `DOCUMENT_LIMIT_CHARS` of it when longer, and the summary says so.
/// Blocks.
pub fn run_document(model: &crate::local_model::Engine, name: &str, text: &str) -> Result<String, String> {
    let text = collapse(text);
    if text.trim().is_empty() {
        return Err(format!("{name} has no text to summarize."));
    }
    if !model.ready() {
        return Err("Summarize needs the free model on this Mac: download it in Settings › Free model.".into());
    }
    let long = text.chars().count() > DOCUMENT_LIMIT_CHARS;
    let given: String = text.chars().take(DOCUMENT_LIMIT_CHARS).collect();
    let prompt = format!("Document: {name}\n\n{given}{}", if long { " …" } else { "" });
    let answer = crate::local_model::chat(model, DOCUMENT_SYSTEM, &prompt, TIMEOUT).map_err(|why| why.to_string())?;
    let summary = tidy(&answer);
    Ok(if long { format!("{summary}\n(The first part only: it's long.)") } else { summary })
}

/// The answer as the bubble shows it: no markdown bullets or bold, no
/// blank lines, what's asked on a line of its own.
pub fn tidy(answer: &str) -> String {
    // "Asks you to" on a line of its own, where the reader looks for it.
    let answer = answer.replace(". Asks you to", ".\nAsks you to");
    answer
        .lines()
        .map(|l| l.trim().trim_start_matches(['-', '*', '•']).trim().replace("**", ""))
        .map(|l| match l.split_once(". ") {
            Some((n, rest)) if n.len() <= 2 && n.chars().all(|c| c.is_ascii_digit()) => rest.to_string(),
            _ => l,
        })
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_out_the_quoted_history() {
        let mail = Mail {
            subject: "Invoice".into(),
            from: "Ana <ana@example.com>".into(),
            body: "Hi,\n\nCan you pay it by Friday?\n\n\n\nThanks\n\nOn Mon, 7 Dec 2026, Bo wrote:\n> the old part\n> more".into(),
        };
        let text = prompt(&mail);
        assert!(text.starts_with("Subject: Invoice\nFrom: Ana <ana@example.com>"));
        assert!(text.contains("Can you pay it by Friday?\n\nThanks"));
        assert!(!text.contains("old part"));
        assert!(!text.contains("wrote:"));
    }

    #[test]
    fn keeps_the_top_of_a_long_mail() {
        let mail = Mail { body: format!("start {}", "word ".repeat(LIMIT_CHARS / 4)), ..Default::default() };
        let text = prompt(&mail);
        assert!(text.starts_with("start"));
        assert!(text.chars().count() <= LIMIT_CHARS + 2);
        assert!(text.ends_with('…'));
    }

    #[test]
    fn plain_lines_for_the_bubble() {
        assert_eq!(tidy("1. **Lunch** on Friday.\n\n- Asks you to reply.\n• 12:00"), "Lunch on Friday.\nAsks you to reply.\n12:00");
        assert_eq!(tidy("Lunch moves to Friday. Asks you to book it."), "Lunch moves to Friday.\nAsks you to book it.");
    }

    #[test]
    fn says_what_it_needs() {
        let nowhere = crate::local_model::Engine::File("/nonexistent.gguf".into());
        assert!(run(&nowhere, &Mail { body: "x".into(), ..Default::default() }).unwrap_err().contains("download"));
        assert!(run(&nowhere, &Mail::default()).unwrap_err().contains("no text"));
        assert!(run_document(&nowhere, "a.docx", "x").unwrap_err().contains("download"));
        assert!(run_document(&nowhere, "a.docx", " \n ").unwrap_err().contains("a.docx has no text"));
    }
}

/// With the model: `BENJI_TEST_GGUF=/path/model.gguf cargo test -p titan-engine
/// summarizes_with_the_model -- --ignored --nocapture`.
#[cfg(test)]
mod with_the_model {
    use super::*;

    #[test]
    #[ignore]
    fn summarizes_with_the_model() {
        let model = std::path::PathBuf::from(std::env::var("BENJI_TEST_GGUF").expect("BENJI_TEST_GGUF"));
        let mails = [
            Mail {
                subject: "Q1 budget review".into(),
                from: "Maria Lind <maria@example.com>".into(),
                body: "Hi Cristian,\n\nWe're moving the Q1 budget review to Thursday 18 December at 14:00 in room Saturn. Could you send me the updated cost sheet for the platform team before Wednesday noon? The total we discussed was 412,000 SEK, so please flag anything above that.\n\nAlso, Johan will join from Oslo, so we'll have a Teams link too.\n\nThanks!\nMaria\n\nOn Tue, 9 Dec 2026, Cristian wrote:\n> Sounds good, see you then.".into(),
            },
            Mail {
                subject: "Hej! Fika på fredag?".into(),
                from: "Erik".into(),
                body: "Hej,\n\nVill du ta en fika på fredag efter lunch? Jag bjuder. Säg till om 13:30 funkar.\n\n/Erik".into(),
            },
            Mail {
                subject: "Your order has shipped".into(),
                from: "Shop".into(),
                body: "Your order #48213 has shipped and should arrive on 15 December. Track it with the link in your account. No action needed.".into(),
            },
        ];
        // `BENJI_TEST_DOCX`: a Word document to sum up too.
        if let Ok(docx) = std::env::var("BENJI_TEST_DOCX") {
            let text = crate::document_tool::perform(crate::document_tool::READ, &serde_json::json!({"path": docx}), None).unwrap();
            let started = std::time::Instant::now();
            let said = run_document(&crate::local_model::Engine::File(model.clone()), &docx, &text).unwrap();
            println!("--- {docx} ({:.1} s)\n{said}\n", started.elapsed().as_secs_f32());
        }
        for mail in &mails {
            let started = std::time::Instant::now();
            let said = run(&crate::local_model::Engine::File(model.clone()), mail).unwrap();
            println!("--- {} ({:.1} s)\n{said}\n", mail.subject, started.elapsed().as_secs_f32());
        }
    }
}
