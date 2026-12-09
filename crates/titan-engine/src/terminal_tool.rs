//! terminal_run and terminal_read: Benji's sessions run a command
//! in the terminal the assistant sits on, the person's own shell with their
//! aliases and environment, where they watch it, and read what its screen
//! shows. And the editor_* tools, for the Neovim running in that terminal:
//! what it shows and its diagnostics, its buffers with unsaved edits,
//! opening a file at a line, and reloading what the agent changed on disk.
//! And window_screenshot: a picture of the window the assistant sits on,
//! for an app nothing else reads (a design in Figma), which the assistant
//! asks the person for first.
//! The helper hands the calls to the assistant (`control::assistant_socket`),
//! which types, reads and talks to Neovim.

use serde_json::{Value, json};

pub const TOOL: &str = "terminal_run";
pub const READ_TOOL: &str = "terminal_read";
pub const EDITOR_STATE: &str = "editor_state";
pub const EDITOR_READ: &str = "editor_read";
pub const EDITOR_OPEN: &str = "editor_open";
pub const EDITOR_RELOAD: &str = "editor_reload";
pub const EDITOR_TOOLS: [&str; 4] = [EDITOR_STATE, EDITOR_READ, EDITOR_OPEN, EDITOR_RELOAD];
pub const LOOK_TOOL: &str = "window_screenshot";

/// Whether the assistant answers it.
pub fn is_tool(name: &str) -> bool {
    name == TOOL || name == READ_TOOL || name == LOOK_TOOL || EDITOR_TOOLS.contains(&name)
}

pub fn look_tool() -> Value {
    json!({"name": LOOK_TOOL,
        "description": "A picture of the window Benji sits on, as the user sees it now, whatever app it is: a design in \
Figma, an editor, a terminal. Use it when the user asks about what is on their screen there and no other tool reads it. \
Benji asks the user before each picture, so it can take a moment; when they don't allow it, don't try again unless they ask. It \
shows only what is in view: when what they mean is out of view or too small to read, ask them to go to it or zoom in, then \
look again.",
        "inputSchema": {"type": "object", "properties": {}}})
}

/// The editor_* tools, in the order they're listed.
pub fn editor_tools() -> Vec<Value> {
    vec![
        json!({"name": EDITOR_STATE,
            "description": "What the Neovim running in the user's terminal shows now: the file and its type, the cursor, \
the mode, the selection, unsaved changes, the open buffers, and the diagnostics (language server errors and warnings) with \
their lines; in a diff or a code review, its windows and which version of which file each shows. In VS Code (through its Claude \
extension): the file in front, the cursor or the selection with its text, and the errors and warnings. Use it when the user says \"this file\", \"here\", \"the selection\" or mentions errors, and before fixing \
diagnostics.",
            "inputSchema": {"type": "object", "properties": {
                "diagnostics": {"type": "integer", "description": "How many of the current file's diagnostics to list, 40 unless given, at most 200."},
            }}}),
        json!({"name": EDITOR_READ,
            "description": "Read a buffer as it is in the user's Neovim, unsaved edits included (Read gives the file on \
disk, which may be older). Lines are numbered as Read numbers them, at most 2000 at a time.",
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string", "description": "The file, absolute or relative to Neovim's working folder; the current buffer unless given."},
                "from": {"type": "integer", "description": "The first line, 1 unless given."},
                "to": {"type": "integer", "description": "The last line."},
            }}}),
        json!({"name": EDITOR_OPEN,
            "description": "Open a file in the user's Neovim (or VS Code) at a line, to show them a place you mean or changed. In \
Neovim it opens in the window that already has it, else in the current one, or in a tab of its own over a diff or review.",
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string", "description": "The file, absolute or relative to Neovim's working folder."},
                "line": {"type": "integer", "description": "The line to put the cursor on."},
                "column": {"type": "integer", "description": "The column, 1 unless given."},
            }, "required": ["path"]}}),
        json!({"name": EDITOR_RELOAD,
            "description": "After you change files on disk, make the user's Neovim show the change: buffers without \
unsaved edits are read again; those with unsaved edits are left alone and listed.",
            "inputSchema": {"type": "object", "properties": {}}}),
    ]
}

pub fn read_tool() -> Value {
    json!({"name": READ_TOOL,
        "description": "Read what the user's terminal shows now, the one Benji sits on: its screen and the lines \
above it, last lines last. Use it after terminal_run to see what the command printed and whether it worked, or when the user \
asks about something in their terminal.",
        "inputSchema": {"type": "object", "properties": {
            "lines": {"type": "integer", "description": "How many of the last lines, 60 unless given, at most 300."},
        }}})
}

pub fn tool() -> Value {
    json!({"name": TOOL,
        "description": "Run a command in the user's own terminal, the one Benji sits on: it is typed at their shell prompt \
and run, with their aliases and environment, where they watch it. Its output isn't returned: terminal_read shows the screen. \
Use it when the user asks to run something in their terminal or for a command they want to see run there.",
        "inputSchema": {"type": "object", "properties": {
            "command": {"type": "string", "description": "The command line, as the user would type it."},
        }, "required": ["command"]}})
}

pub const PROMPT: &str = "You run inside Benji, which sits on the user's terminal. Your Bash runs in a shell of your own, \
which the user doesn't see. When they ask you to run something (a command, their tests, lint, a build, one of their aliases), \
run it in their terminal with mcp__titan__terminal_run (load it with ToolSearch), not in your Bash, even when you will act on \
what it prints, as in \"run the tests and fix what fails\". It types the command at their prompt and runs it, where they watch. \
mcp__titan__terminal_read shows what their terminal shows: read it after running something for the output or to check it \
worked (a long command may still be running: read again), and when they ask about their terminal. Keep your Bash for your own \
work: reading and searching files, git, and checks nobody asked to see. When they only asked to run a command and it ran fine, \
end your turn without replying: they watched it run. Reply when it failed or couldn't run, saying why. A message may begin with [Benji sits on …]: the window the user is looking at now and its folder, which can differ \
from your working folder and from where earlier messages were. Answer about that window, and work in that folder (cd there) when \
asked to do something; the terminal tools work only when it sits on a terminal. mcp__titan__window_screenshot gives a picture of \
that window, whatever app it is: look with it when they ask about what they see there and no other tool reads it. When the user works in Neovim in that \
terminal, the note says what it has open, and the mcp__titan__editor_* tools work with it: editor_state for what they're looking \
at (file, cursor, selection, diagnostics), editor_read for a buffer with their unsaved edits, editor_open to show them a file at a \
line, and editor_reload after you edit files on disk, so their editor shows your changes. When the note says VS Code has its Claude \
extension, editor_state tells what they have in front there (file, cursor or selection, errors) and editor_open shows them a file \
at a line; editor_read doesn't work there, so Read the file (their unsaved edits aren't visible). When the note says a review, they ask about the change under the cursor: look at \
editor_state and the diff (git diff, git log) before answering, and review only, changing nothing unless asked. Never edit a file the editor reports \
as having unsaved changes without asking first. Keep replies short: they show in a small box under the user's window.";
