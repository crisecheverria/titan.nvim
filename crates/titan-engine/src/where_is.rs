//! "Where's Export?": whether something asked is about finding a control
//! on screen, and which control it is (`decide.rs`). The app reads the
//! controls and points; this is the words.

use std::time::Duration;

use crate::decide::{self, Kind, Question};
use crate::local_model::{self, Failure};

/// Openings of a question about where something is, in the languages
/// tried. What follows may still be about something else ("where's my
/// meeting?"): then no control fits, and it's answered as anything is.
const OPENINGS: &[&str] = &[
    "where is", "where's", "wheres", "where are", "where do i", "where can i", "where would i", "where to", "show me where", "point at", "point to", "point me to",
    "how do i find", "dónde", "donde", "en dónde", "muéstrame dónde", "var är", "var finns", "var hittar jag", "var kan jag", "visa var",
];

/// Whether `asked` may be about finding a control on screen.
pub fn asks_where(asked: &str) -> bool {
    let said = asked.trim_start_matches(|c: char| !c.is_alphanumeric()).to_lowercase().replace('\u{2019}', "'");
    let said = ["hey benji", "benji", "hey", "ok", "please"].iter().fold(said.as_str(), |s, p| match s.strip_prefix(p) {
        Some(rest) if rest.starts_with([' ', ',']) => rest.trim_start_matches([' ', ',']),
        _ => s,
    });
    // One short question: a paragraph that opens so is something else.
    said.chars().count() <= 120 && OPENINGS.iter().any(|o| said.strip_prefix(o).is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '?'])))
}

/// Under this, it isn't sure enough to point.
pub const SURE: f64 = 0.6;

/// From this on, it leans to it: enough when the person said its name.
const LEANS: f64 = 0.2;

/// Whether `asked` has the name of `option` ("Bluetooth [button]",
/// "Go › Connect to Server… [menu item]") in it, whole.
fn says(asked: &str, option: &str) -> bool {
    let name = option.rsplit_once(" [").map_or(option, |(name, _)| name);
    let name = plain(name.rsplit('\u{203a}').next().unwrap_or(name));
    !name.is_empty() && format!(" {} ", plain(asked)).contains(&format!(" {name} "))
}

const WHICH: &str = "Which of these does the person need? Pick the closest one, even if they call it something else. \
Choose none only if they ask about something outside this app: a real place, a person, a meeting, a lost thing.";

/// Words of someone who wants to search: without one, a search field is
/// only the nearest thing to what isn't there ("where are my keys?").
const SEARCHING: &[&str] = &["search", "find", "look", "busca", "sök", "hitta"];

fn question(options: &[String]) -> Question {
    let mut answers = vec![("none".to_string(), "none of these".to_string())];
    // The rest wouldn't have labels.
    answers.extend(options.iter().take(decide::MOST - 1).enumerate().map(|(i, o)| (i.to_string(), o.clone())));
    Question { name: "where".into(), instructions: WHICH.into(), kind: Kind::Choice(answers) }
}

/// Has the model read `options` before the question is finished, so
/// `which` is quick. Blocks.
pub fn ready(options: &[String], limit: Duration) -> Result<(), Failure> {
    if options.is_empty() {
        return Ok(());
    }
    decide::prepare(&local_model::quick()?, &question(options), limit)
}

/// Which of `options` (each its name and kind: "Export… [menu item]") is
/// asked for, by its place in the list, when the model is sure. Blocks;
/// starts the small model's server if it isn't running.
pub fn which(asked: &str, app: &str, options: &[String], limit: Duration) -> Result<Option<(usize, f64)>, Failure> {
    if options.is_empty() {
        return Ok(None);
    }
    let engine = local_model::quick()?;
    let evidence = format!("The app: {app}\nThe person said: \"{}\"", crate::clip(asked, 200));
    let answer = decide::decide(&engine, &evidence, &[question(options)], limit)?.remove(0);
    // `BENJI_WHERE=1`: what it leaned to, on stderr.
    if std::env::var_os("BENJI_WHERE").is_some() {
        let name = |k: &str| k.parse::<usize>().ok().and_then(|i| options.get(i)).cloned().unwrap_or("none".into());
        eprintln!("   {} answers, {} ms: {}", options.len() + 1, answer.ms, answer.probabilities.iter().take(3).map(|(k, p)| format!("{} {p:.2}", name(k))).collect::<Vec<_>>().join("; "));
    }
    let sure = answer.probabilities.first().map_or(0., |p| p.1);
    // Torn between a few, the one said by name is it: "where do I turn on
    // bluetooth?" between Wi-Fi and Bluetooth.
    let said = answer.probabilities.iter().take_while(|(_, p)| *p >= LEANS).filter_map(|(k, _)| k.parse::<usize>().ok()).find(|i| says(asked, &options[*i]));
    let found = answer.choice.parse::<usize>().ok().filter(|_| sure >= SURE).or(said);
    let searching = SEARCHING.iter().any(|w| asked.to_lowercase().contains(w));
    Ok(found.filter(|i| searching || !options[*i].to_lowercase().contains("search")).map(|i| (i, sure)))
}

/// Words that only lead up to what's asked for, or say what kind it is.
const FILLER: &[&str] = &["the", "a", "an", "my", "this", "that", "button", "menu", "icon", "option", "command", "link", "field", "tab", "please", "make", "create", "open", "go", "to", "el", "la", "los", "las", "botón", "knappen"];

/// `text` as it's said: lower case, no marks, single spaces.
fn plain(text: &str) -> String {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// What's asked for, when it's named: "archive" of "where's the Archive
/// button?".
fn named(asked: &str) -> String {
    let said = asked.trim_start_matches(|c: char| !c.is_alphanumeric()).to_lowercase().replace('\u{2019}', "'");
    let rest = OPENINGS.iter().filter_map(|o| said.strip_prefix(o)).min_by_key(|r| r.len()).unwrap_or(&said).to_string();
    plain(&rest).split(' ').filter(|w| !FILLER.contains(w) && !matches!(*w, "is" | "are" | "está" | "están")).collect::<Vec<_>>().join(" ")
}

/// The one of `names` said as it's written ("where's Export as PDF?"):
/// sure without asking a model. The first, when more are called the same.
pub fn by_name(asked: &str, names: &[&str]) -> Option<usize> {
    let wanted = named(asked);
    (!wanted.is_empty()).then(|| names.iter().position(|n| plain(n) == wanted)).flatten()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_name_in_the_question() {
        assert!(says("where do I turn on bluetooth?", "Bluetooth [button]"));
        assert!(says("where can I connect to server", "Go \u{203a} Connect to Server\u{2026} [menu item]"));
        assert!(!says("where do I turn on bluetooth?", "Wi-Fi [button]"));
        assert!(!says("where do I get information", "Info [button]"));
    }

    #[test]
    fn a_control_said_by_name() {
        let names = ["Reply", "Archive", "Export as PDF…", "Reply All"];
        assert_eq!(by_name("where's the Archive button?", &names), Some(1));
        assert_eq!(by_name("where is export as pdf", &names), Some(2));
        assert_eq!(by_name("where's reply all?", &names), Some(3));
        assert_eq!(by_name("where do I answer everyone?", &names), None);
        assert_eq!(by_name("where's", &names), None);
        assert_eq!(by_name("where do I make a new folder?", &["New Folder with Selection", "New Folder"]), Some(1));
    }

    use super::*;

    #[test]
    fn a_question_about_where_something_is() {
        for said in ["where's Export?", "Where is the archive button", "where do I change the time zone", "Where\u{2019}s export", "¿Dónde está exportar?", "var är papperskorgen", "Benji, where's Export?", "show me where junk is"] {
            assert!(asks_where(said), "{said}");
        }
        for said in ["what do I have tomorrow?", "remind me where I parked", "whereas this is different", "open the downloads", "where"] {
            assert_eq!(asks_where(said), false, "{said}");
        }
        assert!(!asks_where(&format!("where is {}", "a long story ".repeat(20))));
    }
}
