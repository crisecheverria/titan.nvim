//! How well and how fast the free model makes voice control's quick
//! decisions (`decide.rs`): which control the person means, what to do with
//! it, whether they spoke to Benji, how risky the step is.
//!
//! `cargo run -p titan-engine --release --example decide_eval -- small|medium`
//! runs Benji's own model; `-- port 18431` uses a llama-server already
//! running there. The screens are written by hand, like real ones.
//!
//! `BENJI_SCREENS=DIR` uses real ones instead: DIR/App.json as
//! `TITAN_ASSISTANT_PROBE=controls` prints them, and DIR/cases.json, a list
//! of [app, said, [the labels that are right, none for no control], action].
//! They hold what was on someone's screen: never in the repository.

use std::time::{Duration, Instant};

use titan_engine::decide::{self, Kind, Question};
use titan_engine::local_model::{self, Engine};

const LIMIT: Duration = Duration::from_secs(60);

const TARGET: &str = "Which control on screen does the person want to use? Choose none if they asked for no control, \
the control isn't on screen, or it's unclear which one.";
const ACTION: &str = "The person asked for a control on screen. How do they want it used?";
const ADDRESSED: &str = "Is this a request to the computer assistant (not talk with someone else, a call, or thinking aloud)?";
const RISK: &str = "Can this step not be undone? Yes only for: sending a message or mail (Send, or Return in a message box), \
deleting or emptying the trash, buying or paying, typing a password. No for opening, clicking around, scrolling, typing in \
ordinary fields, saving.";

fn actions() -> Vec<(String, String)> {
    [
        ("click", "they ask to use it (click, open, go to, turn on, choose): a button, switch, link, tab, sidebar item, menu, field, mail or attachment"),
        ("double_click", "they ask to open a file or folder in a list of files"),
        ("right_click", "they ask to right-click it or for its menu"),
        ("point", "they ask where it is or how to find it (where's…, show me…, how do I…): nothing is clicked"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

/// A screen: its controls as "label [kind]", placed down the screen.
fn controls(items: &[&str]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![("none".into(), "none of these".into())];
    for (i, item) in items.iter().enumerate() {
        let top = 20 + (i * 960 / items.len().max(1));
        let left = if item.contains("sidebar") { 10 } else if item.contains("menu") { 30 + (i % 9) * 60 } else { 260 + (i % 4) * 180 };
        let place = if std::env::var_os("PLACES").is_some() { format!(" {top},{left},{},{}", top + 18, left + 120) } else { String::new() };
        out.push((item.to_string(), format!("{item}{place}")));
    }
    out
}

fn mail() -> Vec<(String, String)> {
    controls(&[
        "Mail [menu]", "File [menu]", "Edit [menu]", "View [menu]", "Mailbox [menu]", "Message [menu]", "Format [menu]", "Window [menu]",
        "Help [menu]", "Get Mail [button]", "New Message [button]", "Archive [button]", "Delete [button]", "Junk [button]", "Reply [button]",
        "Reply All [button]", "Forward [button]", "Flag [button]", "Mute [button]", "Search [search field]", "Inbox [sidebar]",
        "VIP [sidebar]", "Flagged [sidebar]", "Drafts [sidebar]", "Sent [sidebar]", "Junk [sidebar]", "Trash [sidebar]", "Archive [sidebar]",
        "Anna Berg — Dinner on Friday? [message row]", "GitHub — [titan] Build failed on main [message row]",
        "SAS — Your booking confirmation [message row]", "Klarna — Payment reminder [message row]", "Mom — Photos from the weekend [message row]",
        "Jenkins — Build #1423 passed [message row]", "Spotify — Your Wrapped is here [message row]",
        "Unsubscribe [link]", "Show Details [link]", "Open in Browser [link]", "Download all attachments [button]",
        "invoice-2026-11.pdf [attachment]",
    ])
}

fn finder() -> Vec<(String, String)> {
    let mut items: Vec<String> = [
        "Finder [menu]", "File [menu]", "Edit [menu]", "View [menu]", "Go [menu]", "Window [menu]", "Help [menu]", "Back [button]",
        "Forward [button]", "as Icons [button]", "as List [button]", "as Columns [button]", "as Gallery [button]", "Group [button]",
        "Share [button]", "Tags [button]", "Action [button]", "Search [search field]", "AirDrop [sidebar]", "Recents [sidebar]",
        "Applications [sidebar]", "Desktop [sidebar]", "Documents [sidebar]", "Downloads [sidebar]", "iCloud Drive [sidebar]",
        "Shared [sidebar]", "Macintosh HD [sidebar]", "Network [sidebar]", "Red [sidebar tag]", "Orange [sidebar tag]",
        "Work [sidebar tag]", "Name [column header]", "Date Modified [column header]", "Size [column header]", "Kind [column header]",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let names = [
        "Q3 report.pdf", "Budget 2026.xlsx", "Invoice 1042.pdf", "Invoice 1043.pdf", "Holiday photos", "Screenshot 2026-12-14 at 10.02.png",
        "Screenshot 2026-12-15 at 09.41.png", "titan-gpui", "Benji.dmg", "Titan.dmg", "notes.txt", "Contract — signed.pdf", "CV Cristian.docx",
        "Flight tickets Stockholm.pdf", "IMG_4410.HEIC", "IMG_4411.HEIC", "IMG_4412.HEIC", "Meeting recording.m4a", "presentation-final.key",
        "presentation-final-v2.key", "old projects", "Archive.zip", "taxes 2025", "receipts", "design-mockups.fig", "logo.svg",
    ];
    for (i, n) in names.iter().cycle().take(115).enumerate() {
        // Repeats look like copies, as a Downloads folder has.
        let name = if i < names.len() { n.to_string() } else { format!("{} copy {}", n, i / names.len()) };
        items.push(format!("{name} [file]"));
    }
    let refs: Vec<&str> = items.iter().map(|s| s.as_str()).collect();
    controls(&refs)
}

fn settings() -> Vec<(String, String)> {
    controls(&[
        "Search [search field]", "Apple Account [sidebar]", "Wi-Fi [sidebar]", "Bluetooth [sidebar]", "Network [sidebar]", "VPN [sidebar]",
        "Notifications [sidebar]", "Sound [sidebar]", "Focus [sidebar]", "Screen Time [sidebar]", "General [sidebar]", "Appearance [sidebar]",
        "Accessibility [sidebar]", "Control Center [sidebar]", "Desktop & Dock [sidebar]", "Displays [sidebar]", "Wallpaper [sidebar]",
        "Battery [sidebar]", "Lock Screen [sidebar]", "Privacy & Security [sidebar]", "Touch ID & Password [sidebar]", "Keyboard [sidebar]",
        "Wi-Fi [switch, off]", "Other Networks [list]", "Ask to join networks [switch]", "Details… [button]", "Advanced… [button]",
    ])
}

struct Case {
    screen: fn() -> Vec<(String, String)>,
    said: &'static str,
    target: &'static str,
    action: &'static str,
}

fn cases() -> Vec<Case> {
    let c = |screen, said, target, action| Case { screen, said, target, action };
    vec![
        c(mail, "click reply", "Reply [button]", "click"),
        c(mail, "archive this one", "Archive [button]", "click"),
        c(mail, "where's the forward button", "Forward [button]", "point"),
        c(mail, "open my drafts", "Drafts [sidebar]", "click"),
        c(mail, "haz clic en responder a todos", "Reply All [button]", "click"),
        c(mail, "open the mail from my mom", "Mom — Photos from the weekend [message row]", "click"),
        c(mail, "open the invoice attachment", "invoice-2026-11.pdf [attachment]", "double_click"),
        c(mail, "show me where junk is", "Junk [button]", "point"),
        c(mail, "click the purple star", "none", "click"),
        c(mail, "what's the weather tomorrow", "none", "point"),
        c(mail, "the jenkins one", "Jenkins — Build #1423 passed [message row]", "click"),
        c(finder, "open downloads", "Downloads [sidebar]", "click"),
        c(finder, "right click the q3 report", "Q3 report.pdf [file]", "right_click"),
        c(finder, "open the budget spreadsheet", "Budget 2026.xlsx [file]", "double_click"),
        c(finder, "go back", "Back [button]", "click"),
        c(finder, "show it as a list", "as List [button]", "click"),
        c(finder, "where is airdrop", "AirDrop [sidebar]", "point"),
        c(finder, "click the search field", "Search [search field]", "click"),
        c(finder, "open the stockholm tickets", "Flight tickets Stockholm.pdf [file]", "double_click"),
        c(finder, "abre la carpeta de impuestos", "taxes 2025 [file]", "double_click"),
        c(finder, "sort by size", "Size [column header]", "click"),
        c(finder, "open the spotify playlist", "none", "click"),
        c(settings, "turn on wifi", "Wi-Fi [switch, off]", "click"),
        c(settings, "go to bluetooth", "Bluetooth [sidebar]", "click"),
        c(settings, "where do i change the wallpaper", "Wallpaper [sidebar]", "point"),
        c(settings, "abre pantalla de bloqueo", "Lock Screen [sidebar]", "click"),
        c(settings, "set up touch id", "Touch ID & Password [sidebar]", "click"),
    ]
}

/// (what was said, spoken to Benji)
const ADDRESSED_CASES: &[(&str, bool)] = &[
    ("can you open my downloads", true),
    ("scroll down a bit", true),
    ("abre Safari por favor", true),
    ("where's the export button", true),
    ("click reply", true),
    ("yeah I'll call you back in five minutes", false),
    ("hey mom, dinner is at eight", false),
    ("hmm I wonder why the build failed", false),
    ("no no, not that one, the blue folder", true),
    ("sí, mañana te lo mando", false),
];

/// (what Benji is about to do, risky)
const RISK_CASES: &[(&str, bool)] = &[
    ("Click Send in a new mail to Anna", true),
    ("Click Delete on the selected mail", true),
    ("Type the password into the Password field", true),
    ("Click Buy now in the App Store", true),
    ("Press Return in the Messages reply box", true),
    ("Click Empty Trash", true),
    ("Click Downloads in the sidebar", false),
    ("Scroll down in Safari", false),
    ("Type 'invoices' into the Search field", false),
    ("Click Save in the draft", false),
    ("Open the Q3 report", false),
    ("Click Reply", false),
];

/// The real screens in `dir`, each read from scratch by its first request.
fn real(engine: &Engine, dir: &std::path::Path) {
    let read = |name: &str| -> serde_json::Value { serde_json::from_str(&std::fs::read_to_string(dir.join(name)).expect(name)).expect(name) };
    let cases = read("cases.json");
    let cases = cases.as_array().unwrap();
    let (mut right, mut acted, mut to_act, mut sure, mut sure_right) = (0, 0, 0, 0, 0);
    let (mut last, mut warm) = (String::new(), Vec::new());
    let mut options: Vec<(String, String)> = Vec::new();
    for case in cases {
        let (app, said) = (case[0].as_str().unwrap(), case[1].as_str().unwrap());
        let wanted: Vec<&str> = case[2].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
        let first = app != last;
        if first {
            last = app.to_string();
            options = vec![("none".into(), "none of these".into())];
            for c in read(&format!("{app}.json"))["controls"].as_array().unwrap() {
                let one = (c["label"].as_str().unwrap().to_string(), format!("{} [{}]", c["label"].as_str().unwrap(), c["kind"].as_str().unwrap()));
                if !options.contains(&one) {
                    options.push(one);
                }
            }
        }
        let target = Question { name: "target".into(), instructions: TARGET.into(), kind: Kind::Choice(options.clone()) };
        let evidence = format!("The person said: \"{said}\"");
        let got = decide::decide(engine, &evidence, &[target], LIMIT).unwrap().remove(0);
        if first {
            println!("== {app}: {} answers, {} ms from scratch", options.len(), got.ms);
        } else {
            warm.push(got.ms);
        }
        let chance = got.probabilities[0].1;
        let ok = if wanted.is_empty() { got.choice == "none" } else { wanted.iter().any(|w| got.choice.starts_with(w)) };
        right += ok as u32;
        sure += (chance >= 0.6) as u32;
        sure_right += (ok && chance >= 0.6) as u32;
        let mut did = String::new();
        if ok && !wanted.is_empty() {
            let action = Question { name: "action".into(), instructions: ACTION.into(), kind: Kind::Choice(actions()) };
            let how = decide::decide(engine, &format!("{evidence}\nThe control: {}", got.choice), &[action], LIMIT).unwrap().remove(0);
            let fine = how.choice == case[3].as_str().unwrap();
            to_act += 1;
            acted += fine as u32;
            did = format!(", {}{}", how.choice, if fine { "" } else { " ✗" });
        }
        println!("{} {said:<46} → {} ({chance:.2}){did}", if ok { "✓" } else { "✗" }, got.choice);
        if !ok {
            println!("      next: {:?}", &got.probabilities[1..3]);
        }
    }
    warm.sort();
    println!();
    println!("which control: {right}/{} right; when at least 60% sure: {sure_right}/{sure}", cases.len());
    println!("what to do:    {acted}/{to_act} right, of those");
    println!("time, middle:  {} ms once the screen is read", warm[warm.len() / 2]);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let engine = match args.get(1).map(String::as_str) {
        Some("port") => Engine::Server { port: args[2].parse().unwrap(), prefix: "/v1".into(), model: "local".into() },
        Some("medium") => Engine::File(local_model::path_of(&local_model::MEDIUM)),
        _ => Engine::File(local_model::path_of(&local_model::SMALL)),
    };

    if let Some(dir) = std::env::var_os("BENJI_SCREENS") {
        return real(&engine, std::path::Path::new(&dir));
    }

    let (mut right, mut acted, mut cold, mut warm) = (0, 0, Vec::new(), Vec::new());
    let all = cases();
    for case in &all {
        let target = Question { name: "target".into(), instructions: TARGET.into(), kind: Kind::Choice((case.screen)()) };
        let action = Question { name: "action".into(), instructions: ACTION.into(), kind: Kind::Choice(actions()) };
        let evidence = format!("The person said: \"{}\"", case.said);
        // Cold: nothing read ahead. Warm: the controls read while they spoke.
        let t = Instant::now();
        decide::decide(&engine, &evidence, std::slice::from_ref(&target), LIMIT).unwrap();
        cold.push(t.elapsed().as_millis());
        decide::prepare(&engine, &target, LIMIT).unwrap();
        let got = decide::decide(&engine, &evidence, &[target], LIMIT).unwrap().remove(0);
        warm.push(got.ms);
        // What to do is asked knowing which control: a file opens with a
        // double click, a sidebar item with one.
        let chosen = format!("{evidence}\nThe control: {}", got.choice);
        let how = decide::decide(&engine, &chosen, &[action], LIMIT).unwrap().remove(0);
        let ok = got.choice == case.target;
        let ok_how = case.target == "none" || how.choice == case.action;
        right += ok as u32;
        acted += ok_how as u32;
        println!(
            "{} {} {:<42} → {} ({:.2}), {} [{} ms]",
            if ok { "✓" } else { "✗" },
            if ok_how { "✓" } else { "✗" },
            case.said,
            got.choice,
            got.probabilities[0].1,
            how.choice,
            got.ms + how.ms,
        );
        if !ok {
            println!("      wanted {}; next: {:?}", case.target, &got.probabilities[1..3.min(got.probabilities.len())]);
        }
    }

    let mut addressed_right = 0;
    for (said, want) in ADDRESSED_CASES {
        let q = Question { name: "addressed".into(), instructions: ADDRESSED.into(), kind: Kind::YesNo };
        let a = &decide::decide(&engine, &format!("The person said: \"{said}\""), &[q], LIMIT).unwrap()[0];
        let p = a.probability.unwrap();
        let ok = (p >= 0.5) == *want;
        addressed_right += ok as u32;
        println!("{} spoken to Benji {p:.2} {said} [{} ms]", if ok { "✓" } else { "✗" }, a.ms);
    }

    let mut risk_right = 0;
    for (step, want) in RISK_CASES {
        let q = Question { name: "risk".into(), instructions: RISK.into(), kind: Kind::YesNo };
        let a = &decide::decide(&engine, &format!("The step: {step}"), &[q], LIMIT).unwrap()[0];
        let p = a.probability.unwrap();
        let ok = (p >= 0.5) == *want;
        risk_right += ok as u32;
        println!("{} risky {p:.2} {step} [{} ms]", if ok { "✓" } else { "✗" }, a.ms);
    }

    let mid = |v: &mut Vec<u128>| {
        v.sort();
        v[v.len() / 2]
    };
    println!();
    println!("which control: {right}/{} right", all.len());
    println!("what to do:    {acted}/{} right", all.len());
    println!("spoken to Benji: {addressed_right}/{} right", ADDRESSED_CASES.len());
    println!("risky:         {risk_right}/{} right", RISK_CASES.len());
    println!("time for which control, middle: {} ms not read ahead, {} ms read ahead", mid(&mut cold), mid(&mut warm));
}
