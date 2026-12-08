//! titan_do and titan_panes for titand's sessions, done in Rex: what their
//! helper sends to titand's control socket (`titand-control.sock`).
//!
//! A session may use the panes it opened. Opening one to run a command,
//! and the first text typed into one, wait for the person's Allow, asked in
//! Neovim (`ask` to every client, `answer` back); "Allow in this pane" lets
//! it type there from then on. Nobody connected, or no answer in time, is
//! a no. Reading and bringing forward its own panes asks nothing.
//!
//! Rex is asked off the main loop where nothing of the host changes
//! (reading, typing, focus), so a slow Rex never holds the feeds up.

use std::sync::mpsc::Sender;
use std::time::Instant;

use serde_json::{Value, json};
use titan_core::control::access::ASK_TIMEOUT;
use titan_core::control::peer::SocketPeer;
use titan_core::control::tools as agent_tools;
use titan_core::control::wire::{self, Pane, Request, Response};

use crate::host::Host;
use crate::rex::Rex;

/// What a session is told about its shells, in Rex or tmux.
pub fn prompt(rex: &Rex) -> String {
    PROMPT.replacen("in Rex,", &format!("in {},", rex.name()), 1)
}

const PROMPT: &str = "To run something the user should watch, a dev server, a build or tests, open a pane for it \
in Rex, beside the user's Neovim: titan_do new_split with direction=right and command=\"npm run dev\" (Titan asks the \
user first); its result names the new pane, which send_text pane=ID can type into later (asked the first time). \
Don't assume the command worked: after a few seconds, titan_do read_pane with pane=ID shows the pane's latest output \
and whether its command still runs or exited, with its exit code. mcp__titan__titan_panes lists your panes. You may use \
only the panes you opened. If the user refuses, ask them what they'd like rather than working around it.";

/// Where titand answers titan_do: beside its own socket.
pub fn socket_beside(main: &std::path::Path) -> std::path::PathBuf {
    main.with_file_name("titand-control.sock")
}

/// A pane a session opened: a Rex block.
#[derive(Clone, Debug)]
pub struct Opened {
    /// What pane= calls it.
    pub id: String,
    pub block: String,
    /// The session that opened it.
    pub owner: String,
    pub name: String,
    pub folder: Option<String>,
    pub command: Option<String>,
    /// The person let it type here without asking again.
    pub typing: bool,
}

pub(crate) enum Waiting {
    Split { request: Request, owner: String },
    Send { pane: String, text: String },
}

pub(crate) struct Ask {
    pub session: String,
    pub text: String,
    pub until: Instant,
    pub waiting: Waiting,
    pub reply: Sender<Vec<u8>>,
}

fn answer(reply: &Sender<Vec<u8>>, response: Response) {
    let _ = reply.send(response.json().into_bytes());
}

/// No Rex, and no tmux.
const NO_SHELLS: &str = "Titan has no shells to open here: it opens them in Rex (macOS) or in tmux, when Neovim runs inside it. Tell the user.";

fn rex_or_fail(rex: &Option<Rex>, reply: &Sender<Vec<u8>>) -> Option<Rex> {
    if rex.is_none() {
        answer(reply, Response::failure(NO_SHELLS));
    }
    rex.clone()
}

/// new_split's direction as Rex says it.
fn direction(request: &Request) -> &'static str {
    let given = request.action.split_once(':').map(|(_, d)| d.to_string()).or_else(|| request.arguments.get("direction").cloned());
    match given.as_deref().map(str::to_lowercase).as_deref() {
        Some("down" | "below") => "below",
        Some("up" | "above") => "above",
        Some("left") => "left",
        _ => "right",
    }
}

impl Host {
    /// A titan_do or titan_panes call; answered on `reply`, now or once the
    /// person has answered.
    pub fn control_call(&mut self, line: &[u8], peer: &SocketPeer, reply: Sender<Vec<u8>>) {
        let Ok(request) = serde_json::from_slice::<Request>(line) else {
            return answer(&reply, Response::failure("Titan could not read the call."));
        };
        let Some(caller) = request.pane.clone().filter(|p| self.hosted(p).is_some()) else {
            return answer(&reply, Response::failure("Titan's panes are for its own sessions, and this isn't one of them."));
        };
        if let Some(refusal) = agent_tools::refusal(&caller, peer) {
            return answer(&reply, Response::failure(refusal));
        }
        let action = request.action.split(':').next().unwrap_or("").to_lowercase();
        // A pane the caller opened, by pane=.
        let mine = |host: &Host, verb: &str| -> Result<Opened, Box<Response>> {
            let Some(target) = request.target.as_deref() else {
                return Err(Box::new(Response::failure(format!("{verb} needs pane=ID; titan_panes lists yours"))));
            };
            match host.panes.iter().find(|p| p.id == target) {
                Some(p) if p.owner == caller => Ok(p.clone()),
                Some(_) => Err(Box::new(Response::failure("That pane belongs to another session."))),
                None => {
                    Err(Box::new(Response::failure(format!("There is no pane {target} of yours; titan_panes lists them. In this Titan you may use only the panes you opened."))))
                }
            }
        };
        match action.as_str() {
            "panes" => {
                let mut panes: Vec<Pane> = self
                    .panes
                    .iter()
                    .filter(|p| p.owner == caller)
                    .map(|p| Pane {
                        id: p.id.clone(),
                        kind: "shell".into(),
                        name: p.name.clone(),
                        folder: p.folder.clone(),
                        command: p.command.clone(),
                        usable: Some(true),
                        access: Some("opened it".into()),
                        ..Default::default()
                    })
                    .collect();
                if let Some(h) = self.hosted(&caller) {
                    panes.insert(
                        0,
                        Pane {
                            id: caller.clone(),
                            kind: "claude".into(),
                            name: h.session.display_name(),
                            folder: h.session.cwd.as_ref().map(|c| c.to_string_lossy().into_owned()),
                            caller: Some(true),
                            ..Default::default()
                        },
                    );
                }
                answer(&reply, Response { ok: true, action: Some("panes".into()), panes: Some(panes), ..Default::default() });
            }
            "new_split" => {
                if rex_or_fail(&self.rex, &reply).is_none() {
                    return;
                }
                match request.command.clone() {
                    Some(command) => {
                        let title = self.hosted(&caller).map(|h| h.session.display_name()).unwrap_or_default();
                        let text = format!("{title} wants to run `{command}` in a new pane beside you.");
                        self.ask(caller.clone(), text, Waiting::Split { request, owner: caller }, reply);
                    }
                    None => {
                        let response = self.split(&request, &caller);
                        answer(&reply, response);
                    }
                }
            }
            "read_pane" => {
                let pane = match mine(self, "read_pane") {
                    Ok(p) => p,
                    Err(r) => return answer(&reply, *r),
                };
                let Some(rex) = rex_or_fail(&self.rex, &reply) else {
                    return;
                };
                let lines = request.arguments.get("lines").and_then(|l| l.parse::<usize>().ok()).unwrap_or(40).min(wire::MAX_READ_LINES);
                std::thread::spawn(move || {
                    let response = match (rex.capture(&pane.block), rex.status(&pane.block)) {
                        (Ok(text), Ok(status)) => Response {
                            ok: true,
                            action: Some("read_pane".into()),
                            pane: Some(pane.id.clone()),
                            text: Some(titan_core::redaction::redact(&wire::tail(&text, lines))),
                            command: pane.command.clone(),
                            running: Some(status.running),
                            exit_code: if status.running { None } else { status.exit_code },
                            ..Default::default()
                        },
                        (Err(e), _) | (_, Err(e)) => Response::failure(format!("Couldn't read that pane: {e}")),
                    };
                    answer(&reply, response);
                });
            }
            "focus_pane" => {
                let pane = match mine(self, "focus_pane") {
                    Ok(p) => p,
                    Err(r) => return answer(&reply, *r),
                };
                let Some(rex) = rex_or_fail(&self.rex, &reply) else {
                    return;
                };
                std::thread::spawn(move || {
                    answer(
                        &reply,
                        match rex.focus(&pane.block) {
                            Ok(()) => Response::ok("focus_pane", Some(pane.id)),
                            Err(e) => Response::failure(e),
                        },
                    )
                });
            }
            "send_text" => {
                let pane = match mine(self, "send_text") {
                    Ok(p) => p,
                    Err(r) => return answer(&reply, *r),
                };
                let text = titan_core::actions::action(&request.action, &request.arguments).ok().and_then(|a| a.argument).and_then(|a| titan_core::actions::unescape(&a));
                let Some(text) = text else {
                    return answer(&reply, Response::failure("send_text needs text="));
                };
                if pane.typing {
                    return self.type_into(pane, text, reply);
                }
                let title = self.hosted(&caller).map(|h| h.session.display_name()).unwrap_or_default();
                let shown = text.trim_end().chars().take(200).collect::<String>();
                let ask = format!("{title} wants to type `{shown}` into its pane {}.", pane.name);
                self.ask(caller, ask, Waiting::Send { pane: pane.id, text }, reply);
            }
            other => answer(
                &reply,
                Response::failure(format!("{other} isn't in this Titan yet (it runs in Neovim); the shell tools are new_split, send_text, read_pane, focus_pane and panes.")),
            ),
        }
    }

    fn type_into(&self, pane: Opened, text: String, reply: Sender<Vec<u8>>) {
        let Some(rex) = rex_or_fail(&self.rex, &reply) else {
            return;
        };
        std::thread::spawn(move || {
            answer(
                &reply,
                match rex.send(&pane.block, &text) {
                    Ok(()) => Response::ok("send_text", Some(pane.id)),
                    Err(e) => Response::failure(e),
                },
            )
        });
    }

    /// Opens the pane now: Rex answers in a moment, and the host must know
    /// the pane before the next call names it.
    fn split(&mut self, request: &Request, owner: &str) -> Response {
        let Some(rex) = self.rex.clone() else {
            return Response::failure(NO_SHELLS);
        };
        let folder = request.folder.clone().or_else(|| self.hosted(owner).and_then(|h| h.session.cwd.clone()).map(|c| c.to_string_lossy().into_owned()));
        let name = request.command.as_deref().map(|c| c.chars().take(40).collect()).unwrap_or_else(|| "shell".to_string());
        let anchor = self.anchor.clone();
        let opened = rex.split(anchor.as_deref(), direction(request), folder.as_deref(), &name, request.command.as_deref()).or_else(|e| {
            // The Neovim it was beside is gone: beside whatever has focus.
            if anchor.is_some() { rex.split(None, direction(request), folder.as_deref(), &name, request.command.as_deref()) } else { Err(e) }
        });
        match opened {
            Ok(block) => {
                let id = format!("{}-{}", rex.name().to_lowercase(), &titan_core::control::new_key()[..8]);
                self.panes.push(Opened { id: id.clone(), block, owner: owner.into(), name, folder, command: request.command.clone(), typing: false });
                Response::ok("new_split", Some(id))
            }
            Err(e) => Response::failure(format!("Couldn't open a pane: {e}")),
        }
    }

    fn ask(&mut self, session: String, text: String, waiting: Waiting, reply: Sender<Vec<u8>>) {
        if self.client_count() == 0 {
            return answer(&reply, Response::failure("Nobody is in Titan to ask, so it wasn't done. Ask the user to open Titan in Neovim, then try again."));
        }
        self.next_ask += 1;
        let id = self.next_ask;
        let title = self.hosted(&session).map(|h| h.session.display_name()).unwrap_or_default();
        self.broadcast(&json!({ "type": "ask", "ask": id, "session": session, "title": title, "text": text, "options": ["once", "pane", "deny"] }));
        self.asks.insert(id, Ask { session, text, until: Instant::now() + ASK_TIMEOUT, waiting, reply });
    }

    /// The person's answer: `once`, `pane` (and from then on in that pane),
    /// or `deny`.
    pub(crate) fn answer_ask(&mut self, id: u64, said: &str) {
        let Some(ask) = self.asks.remove(&id) else {
            return;
        };
        self.broadcast(&json!({ "type": "asked", "ask": id, "answer": said }));
        if said != "once" && said != "pane" {
            return answer(&ask.reply, Response::failure("The user said no. Don't work around it; ask them what they'd like instead."));
        }
        match ask.waiting {
            Waiting::Split { request, owner } => {
                let response = self.split(&request, &owner);
                if said == "pane"
                    && let Some(id) = &response.pane
                    && let Some(p) = self.panes.iter_mut().find(|p| &p.id == id)
                {
                    p.typing = true;
                }
                answer(&ask.reply, response);
            }
            Waiting::Send { pane, text } => {
                let Some(p) = self.panes.iter_mut().find(|p| p.id == pane) else {
                    return answer(&ask.reply, Response::failure("That pane is gone."));
                };
                if said == "pane" {
                    p.typing = true;
                }
                let p = p.clone();
                self.type_into(p, text, ask.reply);
            }
        }
    }

    /// Questions nobody answered in time are a no.
    pub(crate) fn expire_asks(&mut self) {
        let now = Instant::now();
        let late: Vec<u64> = self.asks.iter().filter(|(_, a)| a.until <= now).map(|(id, _)| *id).collect();
        for id in late {
            if let Some(ask) = self.asks.remove(&id) {
                self.broadcast(&json!({ "type": "asked", "ask": id, "answer": "late" }));
                answer(&ask.reply, Response::failure(format!("Nobody answered within {}s, so it wasn't done.", ASK_TIMEOUT.as_secs())));
            }
        }
    }

    /// What clients are asked, for one that connects while a question waits.
    pub(crate) fn open_asks(&self) -> Vec<Value> {
        self.asks.iter().map(|(id, a)| json!({ "type": "ask", "ask": id, "session": a.session, "text": a.text, "options": ["once", "pane", "deny"] })).collect()
    }
}
