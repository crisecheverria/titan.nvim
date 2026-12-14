//! document_read, document_create and document_edit: Benji's sessions
//! work with Word documents, which their own Read and Edit show nothing of.
//! Answered by the helper itself: they need no window and no permission.
//!
//! A .docx is a zip whose text is in `word/document.xml`, in paragraphs
//! (`w:p`) of runs (`w:r`), each run a piece of text (`w:t`) with its own
//! formatting; one sentence is often several runs. document_edit changes
//! text there, in place, so the styles, comments and tracked changes of
//! everything else stay as they were: what replaces a piece takes the
//! formatting of the run it starts in. It never converts the document.
//!
//! Creating one is a conversion: Markdown to HTML, and HTML to .docx with
//! macOS's `textutil`, so with plain styling only. The zip is read and
//! written with the system's `unzip` and `zip`.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

pub const READ: &str = "document_read";
pub const CREATE: &str = "document_create";
pub const EDIT: &str = "document_edit";
pub const TOOLS: [&str; 3] = [READ, CREATE, EDIT];

/// Those that only look: allowed without asking.
pub const READ_ONLY: &[&str] = &[READ];

/// How much of a document one document_read gives.
const MOST: usize = 60_000;
/// The text of a .docx, in its zip.
const BODY: &str = "word/document.xml";
/// What document_create writes, by the file's ending.
const WRITTEN: [&str; 3] = ["docx", "rtf", "odt"];
/// What document_read reads through `textutil`.
const CONVERTED: [&str; 6] = ["doc", "rtf", "rtfd", "odt", "webarchive", "wordml"];

pub fn is_tool(name: &str) -> bool {
    TOOLS.contains(&name)
}

/// The document_* tools, in the order they're listed.
pub fn tools() -> Vec<Value> {
    vec![
        json!({"name": READ,
            "description": "The text of a Word document (.docx; also .doc, .rtf, .odt), a paragraph a line, which Read \
shows nothing of. For a .docx it is the text document_edit finds, and it says when the document has tracked changes or comments.",
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string", "description": "The document, absolute or relative to the session's folder."},
                "from": {"type": "integer", "description": "The first paragraph to give, 1 unless given: for the rest of a long document."},
            }, "required": ["path"]}}),
        json!({"name": CREATE,
            "description": "Make a new Word document (.docx; also .rtf, .odt) from Markdown: headings, bold, italics, \
lists, links and tables, with plain styling, no Word styles or page layout. It never replaces a file that is there: to change \
a document, use document_edit.",
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string", "description": "Where to make it, absolute or relative to the session's folder, ending in .docx."},
                "markdown": {"type": "string", "description": "What it says, in Markdown."},
            }, "required": ["path", "markdown"]}}),
        json!({"name": EDIT,
            "description": "Change a piece of text in a .docx, in place: everything else in the document keeps its \
styles, comments and tracked changes, and the new text takes the formatting of where the old began. `old` is text within one \
paragraph, as document_read shows it, and must be there once unless `all` is true. It changes the document's body, not its \
headers, footers or notes.",
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string", "description": "The .docx, absolute or relative to the session's folder."},
                "old": {"type": "string", "description": "The text to replace, exactly as document_read shows it, within one paragraph."},
                "new": {"type": "string", "description": "The text in its place; empty to take the old out. A new line in it is a line break in the same paragraph."},
                "all": {"type": "boolean", "description": "Replace every place it is; false unless given."},
            }, "required": ["path", "old", "new"]}}),
    ]
}

pub const PROMPT: &str = "For Word documents, use the mcp__titan__document_* tools (load them with ToolSearch): document_read \
for the text of a .docx (and of .doc, .rtf, .odt), as Read shows nothing of one; document_edit to change a piece of text in a \
.docx in place, which keeps its styles, comments and tracked changes; document_create to make a new one from Markdown, with \
plain styling. Never rewrite a whole document to make a small edit: change it with document_edit, a piece at a time. A document \
made again with document_create loses the formatting the first one had, so say so before replacing one that way.";

/// A document_* call, in the session's `folder`.
pub fn perform(tool: &str, arguments: &Value, folder: Option<&Path>) -> Result<String, String> {
    let text = |key: &str| arguments[key].as_str().unwrap_or_default();
    let path = Some(text("path").trim()).filter(|p| !p.is_empty()).map(|p| resolve(p, folder)).ok_or_else(|| format!("{tool} needs a path."))?;
    match tool {
        READ => read(&path, arguments["from"].as_u64().unwrap_or(1).max(1) as usize),
        CREATE => create(&path, text("markdown")),
        EDIT => edit(&path, text("old"), text("new"), arguments["all"].as_bool().unwrap_or(false)),
        _ => Err(format!("There is no tool {tool}.")),
    }
}

fn resolve(path: &str, folder: Option<&Path>) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        return crate::paths::home_dir().join(rest);
    }
    match folder {
        Some(folder) if !Path::new(path).is_absolute() => folder.join(path),
        _ => PathBuf::from(path),
    }
}

/// The file's ending, in small letters.
fn ending(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn there(path: &Path) -> Result<(), String> {
    if path.is_file() || (path.is_dir() && ending(path) == "rtfd") { Ok(()) } else { Err(format!("There is no document at {}.", path.display())) }
}

// --- The XML of a document's body -----------------------------------------

#[derive(Debug, PartialEq)]
enum Token<'a> {
    Open(&'a str, Range<usize>),
    Close(&'a str),
    /// An element closed as it opens: `<w:tab/>`.
    Empty(&'a str),
    Text(Range<usize>),
}

/// The tags and the text between them, with where each is in `xml`.
/// Comments, instructions and the like are passed over.
fn tokens(xml: &str) -> Vec<Token<'_>> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < xml.len() {
        let rest = &xml[at..];
        if !rest.starts_with('<') {
            let end = rest.find('<').map_or(xml.len(), |n| at + n);
            found.push(Token::Text(at..end));
            at = end;
            continue;
        }
        let past = |mark: &str| rest.find(mark).map_or(xml.len(), |n| at + n + mark.len());
        if let Some(end) = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>"), ("<!", ">")].iter().find(|(start, _)| rest.starts_with(start)).map(|(_, end)| past(end)) {
            at = end;
            continue;
        }
        // To the tag's end, past a > inside a quoted value.
        let mut quote = None;
        let mut end = None;
        for (n, byte) in rest.bytes().enumerate().skip(1) {
            match (quote, byte) {
                (Some(open), _) if open == byte => quote = None,
                (None, b'"' | b'\'') => quote = Some(byte),
                (None, b'>') => {
                    end = Some(at + n + 1);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = end else { break };
        let inside = &xml[at + 1..end - 1];
        found.push(match (inside.strip_prefix('/'), inside.ends_with('/')) {
            (Some(closed), _) => Token::Close(name_of(closed)),
            (None, true) => Token::Empty(name_of(inside)),
            (None, false) => Token::Open(name_of(inside), at..end),
        });
        at = end;
    }
    found
}

fn name_of(tag: &str) -> &str {
    tag.split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or_default()
}

/// A piece of text in the body: its `<w:t>` tag, and the text itself, as
/// written (with `&amp;` for &).
#[derive(Debug)]
struct Piece {
    tag: Range<usize>,
}

/// A character of a paragraph, and where it is written in the XML.
#[derive(Clone, Debug)]
struct Shown {
    is: char,
    /// The piece it is in; none for a tab or a line break, which are
    /// elements of their own.
    piece: Option<usize>,
    written: Range<usize>,
}

#[derive(Debug, Default)]
struct Body {
    pieces: Vec<Piece>,
    paragraphs: Vec<Vec<Shown>>,
}

/// `&amp;` and its like at the start of `text`: the character, and how
/// long it is written.
fn entity(text: &str) -> Option<(char, usize)> {
    let end = text.strip_prefix('&')?.find(';').filter(|n| *n <= 10)? + 1;
    let name = &text[1..end];
    let is = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let code = match name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => name.strip_prefix('#')?.parse().ok()?,
            };
            char::from_u32(code)?
        }
    };
    Some((is, end + 1))
}

/// The paragraphs of a document's body, each as the characters it shows.
/// Text Word took out as a tracked change isn't shown (`w:delText`), nor
/// the older copy Word keeps of a text box (`mc:Fallback`).
fn body(xml: &str) -> Body {
    let mut body = Body::default();
    // The paragraphs open now, the innermost last: a text box is paragraphs within one.
    let mut open: Vec<usize> = Vec::new();
    let (mut older, mut stops) = (0usize, 0usize);
    let mut tag: Option<Range<usize>> = None;
    for token in tokens(xml) {
        match token {
            Token::Open("mc:Fallback", _) => older += 1,
            Token::Close("mc:Fallback") => older = older.saturating_sub(1),
            _ if older > 0 => {}
            // A paragraph's tab stops are `w:tab` too, in `w:tabs`.
            Token::Open("w:tabs", _) => stops += 1,
            Token::Close("w:tabs") => stops = stops.saturating_sub(1),
            Token::Open("w:p", _) => {
                body.paragraphs.push(Vec::new());
                open.push(body.paragraphs.len() - 1);
            }
            Token::Empty("w:p") => body.paragraphs.push(Vec::new()),
            Token::Close("w:p") => {
                open.pop();
            }
            Token::Open("w:t", at) => tag = Some(at),
            Token::Close("w:t") => tag = None,
            Token::Text(at) => {
                if let (Some(tag), Some(&paragraph)) = (&tag, open.last()) {
                    body.pieces.push(Piece { tag: tag.clone() });
                    let piece = body.pieces.len() - 1;
                    let mut i = at.start;
                    while i < at.end {
                        let rest = &xml[i..at.end];
                        let (is, long) = entity(rest).or_else(|| rest.chars().next().map(|c| (c, c.len_utf8()))).unwrap_or((' ', 1));
                        body.paragraphs[paragraph].push(Shown { is, piece: Some(piece), written: i..i + long });
                        i += long;
                    }
                }
            }
            Token::Empty(name @ ("w:tab" | "w:br" | "w:cr")) if stops == 0 => {
                if let Some(&paragraph) = open.last() {
                    body.paragraphs[paragraph].push(Shown { is: if name == "w:tab" { '\t' } else { '\n' }, piece: None, written: 0..0 });
                }
            }
            _ => {}
        }
    }
    body
}

fn said(paragraph: &[Shown]) -> String {
    paragraph.iter().map(|c| c.is).collect()
}

/// `text` as it is written inside a `<w:t>`: a new line as a line break
/// and a tab as a tab, which are elements between two pieces of text.
fn written(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' => out.push_str("</w:t><w:br/><w:t xml:space=\"preserve\">"),
            '\t' => out.push_str("</w:t><w:tab/><w:t xml:space=\"preserve\">"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// The body `xml` with `old` replaced by `new`, and in how many places.
fn replaced(xml: &str, old: &str, new: &str, all: bool) -> Result<(String, usize), String> {
    let wanted: Vec<char> = old.chars().filter(|c| *c != '\r').collect();
    if wanted.is_empty() {
        return Err("document_edit needs old: the text to replace, as document_read shows it.".into());
    }
    if old == new {
        return Err("old and new are the same: nothing to change.".into());
    }
    let body = body(xml);
    let mut places: Vec<(usize, usize)> = Vec::new();
    for (paragraph, shown) in body.paragraphs.iter().enumerate() {
        let mut start = 0;
        while start + wanted.len() <= shown.len() {
            if shown[start..start + wanted.len()].iter().map(|c| c.is).eq(wanted.iter().copied()) {
                places.push((paragraph, start));
                start += wanted.len();
            } else {
                start += 1;
            }
        }
    }
    match places.len() {
        0 => return Err("old isn't in the document's body: give it exactly as document_read shows it, quotes and spaces included, and within one paragraph.".into()),
        many if many > 1 && !all => return Err(format!("old is there {many} times: give more of the text around the one you mean, or all: true for every one.")),
        _ => {}
    }
    // Only what differs is changed: what old and new begin and end with
    // stays as it is, with its formatting. A whole sentence given to change
    // its date changes the date alone, which keeps the date's bold.
    let given: Vec<char> = new.chars().filter(|c| *c != '\r').collect();
    let same_start = wanted.iter().zip(&given).take_while(|(a, b)| a == b).count();
    let same_end = wanted[same_start..].iter().rev().zip(given[same_start..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (cut, put) = (same_start..wanted.len() - same_end, given[same_start..given.len() - same_end].iter().collect::<String>());
    let mut changes: Vec<(Range<usize>, String)> = Vec::new();
    // Spaces at a piece's ends are kept only when its tag says so.
    let mut kept: Vec<usize> = Vec::new();
    let mut keep_spaces = |piece: Option<usize>, changes: &mut Vec<(Range<usize>, String)>| {
        let tag = &body.pieces[piece.unwrap_or_default()].tag;
        if !xml[tag.clone()].contains("xml:space") && !kept.contains(&tag.start) {
            kept.push(tag.start);
            changes.push((tag.end - 1..tag.end - 1, " xml:space=\"preserve\"".into()));
        }
    };
    for (paragraph, start) in &places {
        let shown = &body.paragraphs[*paragraph];
        let span = &shown[start + cut.start..start + cut.end];
        if span.is_empty() {
            // Only added: into the piece of the letter before, else after.
            let (at, by) = if cut.start > 0 { (shown[start + cut.start - 1].written.end, &shown[start + cut.start - 1]) } else { (shown[*start].written.start, &shown[*start]) };
            if by.piece.is_none() {
                return Err("new adds text beside a tab or a line break, which document_edit leaves as they are: give old with a letter of text on that side.".into());
            }
            changes.push((at..at, written(&put)));
            keep_spaces(by.piece, &mut changes);
            continue;
        }
        if span.iter().any(|c| c.piece.is_none()) {
            return Err("old goes across a tab or a line break, which document_edit leaves as they are: change the text on one side of it.".into());
        }
        let mut first = 0;
        while first < span.len() {
            let piece = span[first].piece;
            let last = (first..span.len()).take_while(|i| span[*i].piece == piece).last().unwrap_or(first);
            // The new text goes where the old began; the rest of the old is taken out.
            changes.push((span[first].written.start..span[last].written.end, if first == 0 { written(&put) } else { String::new() }));
            keep_spaces(piece, &mut changes);
            first = last + 1;
        }
    }
    // From the end, so that what is before stays where it was.
    changes.sort_by_key(|change| std::cmp::Reverse(change.0.start));
    let mut out = xml.to_string();
    for (at, with) in changes {
        out.replace_range(at, &with);
    }
    Ok((out, places.len()))
}

// --- The files -----------------------------------------------------------

/// A folder of its own to work in, gone when dropped.
struct Work(PathBuf);

impl Work {
    fn new() -> Result<Work, String> {
        let dir = std::env::temp_dir().join(format!("benji-document-{}", crate::new_key()));
        std::fs::create_dir_all(dir.join("word")).map_err(|e| format!("Couldn't make a folder to work in: {e}"))?;
        Ok(Work(dir))
    }

    /// A copy of the .docx at `path`, under a plain name (`unzip` reads
    /// brackets in a name as a pattern), and the XML of its body.
    fn open(&self, path: &Path) -> Result<(PathBuf, String), String> {
        let copy = self.0.join("document.docx");
        std::fs::copy(path, &copy).map_err(|e| format!("{} couldn't be read: {e}", path.display()))?;
        let out = Command::new("/usr/bin/unzip").arg("-p").arg(&copy).arg(BODY).output().map_err(|e| format!("unzip couldn't be run: {e}"))?;
        let xml = String::from_utf8(out.stdout).ok().filter(|xml| out.status.success() && !xml.is_empty());
        Ok((copy, xml.ok_or_else(|| format!("{} isn't a Word document that can be read: there is no text ({BODY}) in it.", path.display()))?))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read(path: &Path, from: usize) -> Result<String, String> {
    there(path)?;
    let kind = ending(path);
    let (paragraphs, notes) = if kind == "docx" || kind == "docm" {
        let work = Work::new()?;
        let (_, xml) = work.open(path)?;
        let mut notes = Vec::new();
        if xml.contains("<w:ins ") || xml.contains("<w:del ") {
            notes.push("It has tracked changes: text taken out by one isn't shown.");
        }
        if xml.contains("<w:commentReference") {
            notes.push("It has comments, which aren't shown.");
        }
        (body(&xml).paragraphs.iter().map(|p| said(p)).collect::<Vec<String>>(), notes)
    } else if CONVERTED.contains(&kind.as_str()) {
        if !cfg!(target_os = "macos") {
            return Err(format!("A .{kind} document is read with macOS's textutil, which this machine doesn't have."));
        }
        let out = Command::new("/usr/bin/textutil").args(["-convert", "txt", "-stdout"]).arg(path).output().map_err(|e| format!("textutil couldn't be run: {e}"))?;
        if !out.status.success() {
            return Err(format!("{} couldn't be read as a document: {}", path.display(), String::from_utf8_lossy(&out.stderr).trim()));
        }
        (String::from_utf8_lossy(&out.stdout).lines().map(String::from).collect(), vec!["document_edit changes .docx documents only."])
    } else {
        return Err(format!("document_read reads Word and rich text documents (.docx, .doc, .rtf, .odt), not .{kind}: Read gives a plain file."));
    };
    let paragraphs: Vec<String> = paragraphs.into_iter().filter(|p| !p.trim().is_empty()).collect();
    let all = paragraphs.len();
    if all == 0 {
        return Ok(format!("{} has no text. {}", path.display(), notes.join(" ")).trim().to_string());
    }
    if from > all {
        return Err(format!("{} has {all} paragraphs: there is none at {from}.", path.display()));
    }
    let mut shown = String::new();
    let mut last = from - 1;
    for paragraph in &paragraphs[from - 1..] {
        if !shown.is_empty() && shown.len() + paragraph.len() > MOST {
            break;
        }
        shown.push_str(paragraph);
        shown.push('\n');
        last += 1;
    }
    let which = match (from, last) {
        (1, last) if last == all => format!("{all} paragraphs"),
        _ => format!("paragraphs {from} to {last} of {all}{}", if last < all { format!("; from: {} gives what follows", last + 1) } else { String::new() }),
    };
    let notes = if notes.is_empty() { String::new() } else { format!(" {}", notes.join(" ")) };
    Ok(format!("{}, {which}.{notes}\n\n{}", path.display(), shown.trim_end()))
}

/// Markdown as a page of HTML, which `textutil` turns into a document.
fn page(markdown: &str) -> String {
    use pulldown_cmark::{Options, Parser, html};
    let mut body = String::new();
    html::push_html(&mut body, Parser::new_ext(markdown, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH));
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>body {{ font-family: Helvetica; font-size: 12pt; }} \
td, th {{ border: 1px solid #999; padding: 4px 8px; }} table {{ border-collapse: collapse; }}</style></head><body>{body}</body></html>"
    )
}

fn create(path: &Path, markdown: &str) -> Result<String, String> {
    let kind = ending(path);
    if !WRITTEN.contains(&kind.as_str()) {
        return Err("document_create makes .docx documents (and .rtf, .odt): end the path with .docx.".into());
    }
    if markdown.trim().is_empty() {
        return Err("document_create needs markdown: what the document says.".into());
    }
    if path.exists() {
        return Err(format!(
            "{} is there already, and document_create never replaces a document: change it with document_edit, which keeps its formatting, or make this one under another name.",
            path.display()
        ));
    }
    if !cfg!(target_os = "macos") {
        return Err("A document is made with macOS's textutil, which this machine doesn't have.".into());
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|e| format!("{} couldn't be made: {e}", folder.display()))?;
    }
    let mut convert = Command::new("/usr/bin/textutil")
        .args(["-convert", &kind, "-format", "html", "-inputencoding", "UTF-8", "-stdin", "-output"])
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("textutil couldn't be run: {e}"))?;
    if let Some(mut stdin) = convert.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(page(markdown).as_bytes());
    }
    let out = convert.wait_with_output().map_err(|e| format!("textutil didn't finish: {e}"))?;
    if !out.status.success() || !path.exists() {
        return Err(format!("The document couldn't be made: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(format!("Made {} from the Markdown, with plain styling: headings, bold, italics, lists, links and tables, no Word styles or page layout.", path.display()))
}

fn edit(path: &Path, old: &str, new: &str, all: bool) -> Result<String, String> {
    there(path)?;
    if !["docx", "docm"].contains(&ending(path).as_str()) {
        return Err("document_edit changes .docx documents only. Another kind would have to be converted, which loses its formatting: say so to the user before doing that.".into());
    }
    let work = Work::new()?;
    let (copy, xml) = work.open(path)?;
    let (changed, places) = match replaced(&xml, old, new, all) {
        Ok(done) => done,
        // Several paragraphs given at once, as document_read shows them, a
        // line each: changed a paragraph at a time, when new has a line for
        // each. Blank lines don't count: models add them between paragraphs.
        Err(why) if old.contains('\n') => {
            let lines = |text: &str| text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()).map(str::to_string).collect::<Vec<_>>();
            let (olds, news) = (lines(old), lines(new));
            if olds.len() != news.len() {
                return Err(format!(
                    "{why} old has {} paragraphs and new {} lines: change one paragraph at a time, or give new a line for each paragraph of old.",
                    olds.len(),
                    news.len()
                ));
            }
            let mut xml = xml.clone();
            let mut places = 0;
            for (old, new) in olds.iter().zip(&news).filter(|(o, n)| o != n) {
                let (changed, here) = replaced(&xml, old, new, all).map_err(|why| format!("In the paragraph \"{}\": {why} Nothing was changed.", crate::clip(old, 60)))?;
                xml = changed;
                places += here;
            }
            if places == 0 {
                return Err("old and new are the same: nothing to change.".into());
            }
            (xml, places)
        }
        Err(why) => return Err(why),
    };
    std::fs::write(work.0.join(BODY), changed).map_err(|e| format!("The change couldn't be written: {e}"))?;
    // The copy's body is replaced in its zip; the rest of it isn't touched.
    let zipped = Command::new("/usr/bin/zip").current_dir(&work.0).args(["-q", "-X", "document.docx", BODY]).output().map_err(|e| format!("zip couldn't be run: {e}"))?;
    if !zipped.status.success() {
        return Err(format!("The document couldn't be put together again: {}", String::from_utf8_lossy(&zipped.stderr).trim()));
    }
    // Beside the document first, then in its place in one step: never half a document.
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let beside = path.with_file_name(format!(".{name}.{}", crate::new_key()));
    let put = std::fs::copy(&copy, &beside).and_then(|_| std::fs::rename(&beside, path));
    if let Err(why) = put {
        let _ = std::fs::remove_file(&beside);
        return Err(format!("{} couldn't be written: {why}", path.display()));
    }
    let where_ = if places == 1 { "one place".to_string() } else { format!("{places} places") };
    Ok(format!(
        "Changed {} in {where_}; the rest of the document is as it was. If it is open in Word or Pages, the user closes and opens it again to see the change.",
        path.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = concat!(
        "<?xml version=\"1.0\"?><w:document><w:body>",
        "<w:p><w:pPr><w:tabs><w:tab w:val=\"left\"/></w:tabs></w:pPr>",
        "<w:r><w:t>The quick </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>brown</w:t></w:r><w:r><w:t xml:space=\"preserve\"> fox &amp; co.</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>Name:</w:t><w:tab/><w:t>Ana</w:t><w:br/><w:t>Role: lead</w:t></w:r>",
        "<w:del w:id=\"1\"><w:r><w:delText>gone</w:delText></w:r></w:del></w:p>",
        "<w:p><w:r><mc:AlternateContent><mc:Choice><w:txbxContent><w:p><w:r><w:t>In a box</w:t></w:r></w:p></w:txbxContent></mc:Choice>",
        "<mc:Fallback><w:txbxContent><w:p><w:r><w:t>In a box</w:t></w:r></w:p></w:txbxContent></mc:Fallback></mc:AlternateContent></w:r>",
        "<w:r><w:t>Around the box, the fox.</w:t></w:r></w:p>",
        "</w:body></w:document>"
    );

    fn shown(xml: &str) -> Vec<String> {
        body(xml).paragraphs.iter().map(|p| said(p)).collect()
    }

    #[test]
    fn a_documents_text_is_its_paragraphs() {
        assert_eq!(shown(DOC), ["The quick brown fox & co.", "Name:\tAna\nRole: lead", "Around the box, the fox.", "In a box"]);
    }

    #[test]
    fn tags_are_told_from_text_and_from_what_isnt_either() {
        let xml = "<?xml version=\"1.0\"?><!-- a > b --><a x=\"1>2\">t &lt; u<b/></a>";
        assert_eq!(tokens(xml), [Token::Open("a", 35..46), Token::Text(46..54), Token::Empty("b"), Token::Close("a")]);
        assert_eq!(tokens("text <unfinished"), [Token::Text(0..5)]);
    }

    #[test]
    fn text_is_changed_across_runs_and_takes_the_first_runs_formatting() {
        let (xml, places) = replaced(DOC, "quick brown fox & co", "slow <red> hen", false).unwrap();
        assert_eq!(places, 1);
        assert_eq!(shown(&xml)[0], "The slow <red> hen.");
        // In the first run, whose tag now keeps its spaces; the bold run is left empty.
        assert!(xml.contains("<w:t xml:space=\"preserve\">The slow &lt;red&gt; hen</w:t>"), "{xml}");
        assert!(xml.contains("<w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\"></w:t>") && xml.contains("<w:t xml:space=\"preserve\">.</w:t>"), "{xml}");
        // Nothing else moved.
        assert_eq!(shown(&xml)[1..], shown(DOC)[1..]);
        assert!(xml.contains("<w:delText>gone</w:delText>") && xml.contains("<w:tab w:val=\"left\"/>"));
    }

    #[test]
    fn only_what_differs_changes_so_formatting_stays() {
        // A whole phrase given, to change one word: the bold word changes in its own run.
        let (xml, _) = replaced(DOC, "The quick brown fox", "The quick black fox", false).unwrap();
        assert_eq!(shown(&xml)[0], "The quick black fox & co.");
        assert!(xml.contains("<w:t>The quick </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">black</w:t>"), "{xml}");
        // Only added: it goes in where it's added, the rest untouched.
        let (xml, _) = replaced(DOC, "quick brown", "quick dark brown", false).unwrap();
        assert_eq!(shown(&xml)[0], "The quick dark brown fox & co.");
        assert!(xml.contains("<w:t xml:space=\"preserve\">The quick dark </w:t>") && xml.contains("<w:b/></w:rPr><w:t>brown</w:t>"), "{xml}");
    }

    #[test]
    fn every_place_only_when_asked() {
        let why = replaced(DOC, "fox", "hen", false).unwrap_err();
        assert!(why.starts_with("old is there 2 times"), "{why}");
        let (xml, places) = replaced(DOC, "fox", "hen", true).unwrap();
        assert_eq!(places, 2);
        assert_eq!((shown(&xml)[0].as_str(), shown(&xml)[2].as_str()), ("The quick brown hen & co.", "Around the box, the hen."));
        // The text in a box is counted once: its older copy isn't looked at.
        assert_eq!(replaced(DOC, "In a box", "Boxed", false).map(|(xml, n)| (n, shown(&xml)[3].clone())), Ok((1, "Boxed".to_string())));
    }

    #[test]
    fn a_new_line_is_a_line_break_and_text_can_be_taken_out() {
        let (xml, _) = replaced(DOC, "Role: lead", "Role: lead\nSince: 2024", false).unwrap();
        assert!(xml.contains("<w:t xml:space=\"preserve\">Role: lead</w:t><w:br/><w:t xml:space=\"preserve\">Since: 2024</w:t>"), "{xml}");
        assert_eq!(shown(&xml)[1], "Name:\tAna\nRole: lead\nSince: 2024");
        let (xml, _) = replaced(DOC, " brown", "", false).unwrap();
        assert_eq!(shown(&xml)[0], "The quick fox & co.");
    }

    #[test]
    fn what_cant_be_changed_says_why() {
        assert!(replaced(DOC, "gone", "back", false).unwrap_err().starts_with("old isn't in the document's body"));
        assert!(replaced(DOC, "co. Name", "x", false).unwrap_err().starts_with("old isn't in"), "not across paragraphs");
        assert!(replaced(DOC, "Name:\tAna", "x", false).unwrap_err().starts_with("old goes across a tab"));
        assert!(replaced(DOC, "", "x", false).unwrap_err().starts_with("document_edit needs old"));
        assert!(replaced(DOC, "fox", "fox", false).unwrap_err().starts_with("old and new are the same"));
    }

    #[test]
    fn characters_written_as_entities_are_one_character() {
        assert_eq!(entity("&amp; co"), Some(('&', 5)));
        assert_eq!(entity("&#233;"), Some(('é', 6)));
        assert_eq!(entity("&#xE9;x"), Some(('é', 6)));
        assert_eq!(entity("& alone"), None);
        assert_eq!(entity("plain"), None);
    }

    #[test]
    fn calls_say_what_they_lack() {
        let call = |tool: &str, arguments: Value| perform(tool, &arguments, Some(Path::new("/nonexistent/folder")));
        assert_eq!(call(READ, json!({})), Err("document_read needs a path.".into()));
        assert_eq!(call(READ, json!({"path": "a.docx"})), Err("There is no document at /nonexistent/folder/a.docx.".into()));
        assert!(call(CREATE, json!({"path": "a.txt", "markdown": "x"})).unwrap_err().starts_with("document_create makes .docx"));
        assert!(call(CREATE, json!({"path": "a.docx", "markdown": " "})).unwrap_err().starts_with("document_create needs markdown"));
        let names: Vec<String> = tools().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, TOOLS);
    }

    /// With macOS's own tools: a document made, read, changed and read
    /// again, and still one macOS opens.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_document_is_made_read_and_changed() {
        let folder = std::env::temp_dir().join(format!("benji-document-test-{}", crate::new_key()));
        let call = |tool: &str, arguments: Value| perform(tool, &arguments, Some(&folder));
        let made = call(CREATE, json!({"path": "notes [draft].docx", "markdown": "# Plan\n\nShip the **first** version in *May*.\n\n- one\n- two\n"})).unwrap();
        assert!(made.starts_with("Made ") && folder.join("notes [draft].docx").is_file(), "{made}");
        assert!(call(CREATE, json!({"path": "notes [draft].docx", "markdown": "again"})).unwrap_err().contains("is there already"));

        let read = call(READ, json!({"path": "notes [draft].docx"})).unwrap();
        assert!(read.contains("Plan\nShip the first version in May."), "{read}");
        // Across the bold and the italic runs.
        let changed = call(EDIT, json!({"path": "notes [draft].docx", "old": "first version in May", "new": "second version in June"})).unwrap();
        assert!(changed.contains("in one place"), "{changed}");
        let read = call(READ, json!({"path": "notes [draft].docx"})).unwrap();
        assert!(read.contains("Ship the second version in June."), "{read}");
        assert!(call(READ, json!({"path": "notes [draft].docx", "from": 99})).unwrap_err().contains("there is none at 99"));
        // Two paragraphs at once, as document_read shows them: a paragraph at a time.
        let both = call(EDIT, json!({"path": "notes [draft].docx", "old": "Plan\nShip the second version in June.", "new": "Our plan\n\nShip the second version in July."})).unwrap();
        assert!(both.contains("in 2 places"), "{both}");
        assert!(call(READ, json!({"path": "notes [draft].docx"})).unwrap().contains("Our plan\nShip the second version in July."));
        let why = call(EDIT, json!({"path": "notes [draft].docx", "old": "Our plan\nShip the second version in July.", "new": "One line only"})).unwrap_err();
        assert!(why.contains("2 paragraphs and new 1 lines"), "{why}");

        // macOS still opens it, and nothing was left beside it.
        let opened = Command::new("/usr/bin/textutil").args(["-convert", "txt", "-stdout"]).arg(folder.join("notes [draft].docx")).output().unwrap();
        assert!(opened.status.success() && String::from_utf8_lossy(&opened.stdout).contains("second version in July"));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
