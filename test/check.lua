-- Headless check of titan.nvim against a running titand on the fake Claude.
-- nvim --headless -u NONE -l check.lua PLUGIN_DIR PROJECT [flood]
vim.opt.rtp:prepend(arg[1])
local project, flood = arg[2], arg[3] == "flood"
local titan = require("titan")
titan.setup({ cmd = false, notify = true, tools = false })
local C = titan._state()
local notices = {}
vim.notify = function(msg) notices[#notices + 1] = msg end
local function check(ok, what)
  if not ok then
    io.stdout:write("FAIL: " .. what .. "\n")
    vim.cmd("cq")
  end
  io.stdout:write("ok: " .. what .. "\n")
end
local function wait(ms, f) return vim.wait(ms, f, 5) end

check(wait(10000, function() return C.pipe ~= nil end), "connects to titand")

-- Two sessions: one in view, one in the background.
local keys = {}
for i = 1, 2 do
  C:request({ op = "new", cwd = project, title = "S" .. i }, function(m) keys[i] = m.session end)
end
check(wait(3000, function() return keys[1] and keys[2] end), "makes two sessions")
check(wait(2000, function() return #C.sessions == 2 end), "the list has both")
titan.open(keys[1])
local feed = C.feeds[keys[1]]
check(feed ~= nil and vim.api.nvim_get_current_buf() == feed.prompt, "opens the feed with the prompt focused")

local function turns(key)
  local n = 0
  for _, s in ipairs(C.sessions) do if s.key == key and s.state ~= "working" then n = 1 end end
  return n
end
local text = flood and "go" or "hello"
vim.api.nvim_buf_set_lines(feed.prompt, 0, -1, false, { text })
vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<C-s>", true, false, true), "x", false)
check(vim.api.nvim_buf_get_lines(feed.prompt, 0, -1, false)[1] == "", "<C-s> sends and empties the prompt")
check(wait(flood and 60000 or 10000, function()
  local lines = table.concat(vim.api.nvim_buf_get_lines(feed.buf, 0, -1, false), "\n")
  return (flood and lines:find("## Part 3", 1, true) or lines:find("reply to hello", 1, true)) and #feed.queue == 0
    and feed.status and feed.status.state ~= "working"
end), "the reply is drawn and the turn ends")
local lines = vim.api.nvim_buf_get_lines(feed.buf, 0, -1, false)
check(vim.tbl_contains(lines, "> " .. text), "the message shows as a quote")
-- How late the flood drew, before the feed is closed and opened again below.
local flood_stats = flood and titan.stats(feed)

-- A picture a tool hands back: a row in the feed, drawn on the rows kept
-- under it. Headless has no terminal to draw in, so vim.ui.img is a
-- recorder here and the terminal is taken to show pictures.
if not flood then
  local Pictures = require("titan.pictures")
  local placed, sent = {}, 0
  local img_was = rawget(vim.ui, "img")
  vim.ui.img = {
    set = function(data_or_id, opts)
      if type(data_or_id) == "string" then
        sent = sent + 1
        placed[sent] = vim.deepcopy(opts)
        return sent
      end
      placed[data_or_id] = vim.tbl_extend("force", placed[data_or_id], opts)
      return data_or_id
    end,
    del = function(id) placed[id] = nil return true end,
  }
  Pictures._assume(true)
  Pictures.rows = 4
  local png = vim.fs.dirname(project) .. "/shot.png"
  local f = io.open(png, "wb")
  f:write(vim.base64.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg=="))
  f:close()
  C:request({ op = "send", session = keys[1], text = "picture " .. png })
  local function feed_text() return table.concat(vim.api.nvim_buf_get_lines(feed.buf, 0, -1, false), "\n") end
  check(wait(10000, function() return feed_text():find("▣ picture 1×1", 1, true) ~= nil end), "a picture a tool hands back has a row: " .. feed_text():sub(-300))
  check(feed_text():find("⎿ a picture", 1, true) ~= nil, "its result says it is a picture")
  local function count() local n = 0 for _ in pairs(placed) do n = n + 1 end return n end
  check(wait(3000, function() return count() == 1 end), "it is drawn: " .. vim.inspect(placed))
  local fwin = vim.fn.win_findbuf(feed.buf)[1]
  local _, at = next(placed)
  local label
  for i, l in ipairs(vim.api.nvim_buf_get_lines(feed.buf, 0, -1, false)) do
    if l:find("▣ picture", 1, true) then label = i end
  end
  local below = vim.fn.screenpos(fwin, label + 1, 1)
  check(at.row == below.row and at.height == 4 and at.width == nil, "on the rows under its row, 4 tall: " .. vim.inspect(at) .. " " .. vim.inspect(below))
  check(vim.tbl_contains(vim.api.nvim_buf_get_lines(feed.buf, label, label + 4, false), "") and
    table.concat(vim.api.nvim_buf_get_lines(feed.buf, label, label + 5, false)) == "", "which are kept blank, and one more")
  -- Too small a window to show it whole: hidden, not drawn over the next.
  local height = vim.api.nvim_win_get_height(fwin)
  -- (Headless, nothing is drawn, so Neovim fires no WinResized or
  -- WinScrolled: they're fired here as a screen would.)
  vim.api.nvim_win_call(fwin, function() vim.cmd("resize 3") end)
  vim.api.nvim_exec_autocmds("WinResized", {})
  check(wait(2000, function() return count() == 0 end), "a window too small for it hides it")
  vim.api.nvim_win_call(fwin, function() vim.cmd("resize " .. height) vim.cmd("normal! Gzb") end)
  vim.api.nvim_exec_autocmds("WinScrolled", {})
  check(wait(2000, function() return count() == 1 end), "and shows it again when there's room")
  -- gf on it opens it in the desktop's viewer.
  local opened
  local open_was = vim.ui.open
  vim.ui.open = function(path) opened = path end
  vim.api.nvim_set_current_win(fwin)
  vim.api.nvim_win_set_cursor(fwin, { label, 0 })
  vim.api.nvim_feedkeys("gf", "x", false)
  vim.ui.open = open_was
  check(opened ~= nil and opened:find("titan%-pictures") ~= nil and vim.fn.readblob(opened) == vim.fn.readblob(png), "gf on it opens the picture: " .. tostring(opened))
  Pictures.rows = 12
  Pictures._assume(nil)
  vim.ui.img = img_was
  feed:focus_prompt()
end

-- Markdown: only replies, messages and an open tool result are read as
-- Markdown, each block on its own; the feed's own rows are Titan's.
if not flood then
  check(vim.bo[feed.buf].filetype == "titan", "the feed's filetype is titan: " .. vim.bo[feed.buf].filetype)
  local start = vim.api.nvim_buf_line_count(feed.buf) - 1
  feed:append({
    { id = "md-a", kind = "assistant", text = "## A heading\n\n- one\n- two" },
    { id = "md-t", kind = "tool", name = "Bash", description = "list files" },
    { id = "md-r", kind = "tool_result", text = "x\n\ny" },
    { id = "md-k", kind = "thinking", text = "first\n\nafter a blank" },
  })
  feed:mark_markdown()
  local parser = vim.treesitter.get_parser(feed.buf, "markdown")
  parser:parse(true)
  -- The Markdown node types that cover each row.
  local function types_at(row)
    local found = {}
    for _, tree in pairs(parser:trees()) do
      local node = tree:root():named_descendant_for_range(row, 0, row, 0)
      while node do
        local sr, _, er = node:range()
        if sr <= row and row <= er and node:type() ~= "document" and node:type() ~= "section" then
          found[#found + 1] = node:type()
        end
        node = node:parent()
      end
    end
    return found
  end
  local rows = vim.api.nvim_buf_get_lines(feed.buf, start, -1, false)
  local function row_of(prefix)
    for i, l in ipairs(rows) do
      if vim.startswith(l, prefix) then return start + i - 1 end
    end
  end
  check(vim.tbl_contains(types_at(row_of("## A heading")), "atx_heading"), "a reply's heading is Markdown")
  check(vim.tbl_contains(types_at(row_of("- two")), "list_item"), "and its list")
  local tool = row_of("  ● Bash")
  check(#types_at(tool) == 0, "the tool's row after the list isn't Markdown: " .. vim.inspect(types_at(tool)))
  check(#types_at(row_of("  ✻ Thinking")) == 0, "nor thinking")
  local marks = vim.api.nvim_buf_get_extmarks(feed.buf, vim.api.nvim_get_namespaces().titan_paint, { tool, 0 }, { tool, -1 }, { details = true })
  local groups = vim.tbl_map(function(m) return m[4].hl_group end, marks)
  check(vim.tbl_contains(groups, "TitanTool") and vim.tbl_contains(groups, "TitanMuted"), "the tool's row is Titan's colours: " .. vim.inspect(groups))
  -- Opened, a tool result's text is Markdown: a code block, its blank line
  -- and all, never an indented one.
  local b = feed.blocks["md-r"]
  b.open = true
  feed:redraw("md-r")
  feed:mark_markdown()
  parser:parse(true)
  local fence = feed:row_of("md-r") + 1
  check(vim.tbl_contains(types_at(fence + 3), "fenced_code_block"), "an open tool result is a code block: " .. vim.inspect(types_at(fence + 3)))
  check(#types_at(feed:row_of("md-r")) == 0, "its ⎿ row isn't")

  -- The reader: a reply written to the session's file; outside tmux, Rex,
  -- kitty, WezTerm, Ghostty and iTerm2 it says where it opens.
  local Reader = require("titan.reader")
  local env = { TMUX = vim.env.TMUX, REX_BLOCK = vim.env.REX_BLOCK, KITTY_WINDOW_ID = vim.env.KITTY_WINDOW_ID, WEZTERM_PANE = vim.env.WEZTERM_PANE, ITERM_SESSION_ID = vim.env.ITERM_SESSION_ID, TERM_PROGRAM = vim.env.TERM_PROGRAM }
  for k in pairs(env) do vim.env[k] = nil end
  local cmd_was = Reader.cmd
  Reader.cmd = "nvim" -- any command there is
  local n = #notices
  local fwin = vim.fn.win_findbuf(feed.buf)[1]
  vim.api.nvim_set_current_win(fwin)
  vim.api.nvim_win_set_cursor(fwin, { feed:row_of("md-a") + 2, 0 })
  vim.api.nvim_feedkeys("R", "x", false)
  local written = table.concat(vim.fn.readfile(Reader.file()), "\n")
  check(written == "## A heading\n\n- one\n- two", "R writes the reply under the cursor for the reader: " .. written)
  check((notices[n + 1] or ""):find("tmux, Rex, kitty, WezTerm, Ghostty or iTerm2", 1, true) ~= nil, "and says where the reader opens: " .. tostring(notices[n + 1]))
  -- Pictures by absolute path become file:// links mddog shows.
  local home = vim.uv.os_homedir()
  local inside = Reader.local_images("![a](" .. arg[1] .. "/README.md) ![b](rel.png)")
  if vim.startswith(arg[1], home) then
    check(inside:find("](file://", 1, true) ~= nil and inside:find("![b](rel.png)", 1, true) ~= nil, "a picture's absolute path is a file:// link for the reader: " .. inside)
  end
  -- A picture's path typed in a message (spaces as "\ "), when the file is
  -- there, shows under that message; Claude's own text is left alone.
  do
    local d = vim.fn.tempname()
    vim.fn.mkdir(d, "p")
    local shot = d .. "/Clean Shot (1).png"
    vim.fn.writefile({ "x" }, shot)
    local typed = shot:gsub(" ", "\\ ")
    local out = Reader.typed_pictures("## You\n\nfix " .. typed .. " and /no/such.png\n\n## Claude\n\nok " .. typed .. "\n")
    local link = "![](" .. shot:gsub(" ", "%%20"):gsub("%(", "%%28"):gsub("%)", "%%29") .. ")"
    check(select(2, out:gsub(vim.pesc(link), "")) == 1 and out:find(link .. "\n\n## Claude", 1, true) ~= nil,
      "a picture's typed path shows under its message, once: " .. out)
    -- A picture the export already links under the message (a tool's) isn't
    -- linked again, nor a typed one Claude reads there: its Read shows it.
    local other = d .. "/tool.png"
    vim.fn.writefile({ "x" }, other)
    local twice = Reader.typed_pictures("## You\n\nlook " .. typed .. "\n\n- Read: " .. shot .. "\n\n![](" .. other .. ")\n\n## Claude\n\nok\n")
    check(select(2, twice:gsub("!%[", "")) == 1 and twice:find("![](" .. other .. ")", 1, true) ~= nil,
      "a picture shows once when Claude reads the path typed, and a tool's isn't linked again: " .. twice)
  end
  -- titan.nvim's own tools: a pinned file whose checksum matches is
  -- unpacked and linked in bin/, and the reader uses it before the PATH's;
  -- one that doesn't match isn't installed.
  do
    local Tools = require("titan.tools")
    local saved_pins, saved_cmd = Tools.pins, Reader.cmd
    local d = vim.fn.tempname()
    vim.fn.mkdir(d .. "/pkg", "p")
    vim.fn.writefile({ "#!/bin/sh", "echo fake mdd" }, d .. "/pkg/mdd")
    vim.fn.setfperm(d .. "/pkg/mdd", "rwxr-xr-x")
    vim.system({ "tar", "-czf", d .. "/mdd.tar.gz", "-C", d .. "/pkg", "mdd" }):wait()
    local sum = vim.system({ "shasum", "-a", "256", d .. "/mdd.tar.gz" }, { text = true }):wait().stdout:match("^%x+")
    local sys, arch = Tools.platform()
    local function pin(tag, sha)
      local asset = ("mdd-%s-%s.tar.gz"):format(sys, arch)
      return { mdd = { repo = "x/mddog", tag = tag, asset = function() return asset end,
        exe = function() return "mdd" end, url = function() return "file://" .. d .. "/mdd.tar.gz" end,
        sha256 = { [asset] = sha } } }
    end
    Tools.pins = pin("titan-v0-bad", ("0"):rep(64))
    local errors
    Tools.install(function(e) errors = e end)
    check(wait(5000, function() return errors ~= nil end) and #errors == 1 and errors[1]:find("isn't the file", 1, true) ~= nil
      and not Tools.current("mdd") and Tools.path("mdd") == nil,
      "a tool whose checksum doesn't match isn't installed: " .. vim.inspect(errors))
    Tools.pins = pin("titan-v0-good", sum)
    errors = nil
    Tools.install(function(e) errors = e end)
    check(wait(5000, function() return errors ~= nil end) and #errors == 0 and Tools.current("mdd")
      and Tools.path("mdd") == vim.fn.stdpath("data") .. "/titan/tools/bin/mdd",
      "a pinned tool is unpacked and linked in bin/: " .. vim.inspect(errors))
    Reader.cmd = "mdd"
    check(Reader.exe() == Tools.path("mdd") and vim.system({ Reader.exe() }, { text = true }):wait().stdout == "fake mdd\n",
      "the reader uses titan.nvim's own mdd: " .. tostring(Reader.exe()))
    vim.fn.delete(vim.fn.stdpath("data") .. "/titan/tools", "rf")
    Tools.pins, Reader.cmd = saved_pins, saved_cmd
  end
  -- Opened, it follows: a new reply of the session in view shows in it.
  local function reader_text() return table.concat(vim.fn.readfile(Reader.file()), "\n") end
  feed.queue[#feed.queue + 1] = { type = "append", items = { { id = "md-b", kind = "assistant", text = "a newer reply" } } }
  feed:flush()
  check(reader_text() == "a newer reply", "a new reply shows in the reader: " .. reader_text())
  -- R on an older reply shows it, and it stays until the next reply.
  vim.api.nvim_set_current_win(fwin)
  vim.api.nvim_win_set_cursor(fwin, { feed:row_of("md-a") + 2, 0 })
  vim.api.nvim_feedkeys("R", "x", false)
  feed.queue[#feed.queue + 1] = { type = "status", status = feed.status }
  feed:flush()
  check(reader_text() == "## A heading\n\n- one\n- two", "an older reply read with R stays: " .. reader_text())
  -- Another session in view: its latest reply.
  titan.open(keys[2])
  local other = C.feeds[keys[2]]
  other.queue[#other.queue + 1] = { type = "append", items = { { id = "md-c", kind = "assistant", text = "the other session's reply" } } }
  other:flush()
  check(reader_text() == "the other session's reply", "the reader follows the session in view: " .. reader_text())
  feed.queue[#feed.queue + 1] = { type = "append", items = { { id = "md-d", kind = "assistant", text = "out of view" } } }
  feed:flush()
  check(reader_text() == "the other session's reply", "not a session out of view: " .. reader_text())
  titan.open(keys[1])
  check(reader_text() == "out of view", "and shows the session switched to: " .. reader_text())
  -- reader_whole (on by default under neorex): R on a reply shows the whole
  -- conversation, and each new reply or /clear writes it whole again.
  titan.config.reader_whole = true
  vim.api.nvim_set_current_win(fwin)
  vim.api.nvim_win_set_cursor(fwin, { feed:row_of("md-a") + 2, 0 })
  vim.api.nvim_feedkeys("R", "x", false)
  check(wait(3000, function() return reader_text():find("^# ") ~= nil end), "with reader_whole, R shows the whole conversation, not the reply: " .. reader_text():sub(1, 80))
  local fetched = 0
  Reader.fetch = function(key, done) fetched = fetched + 1; done("whole " .. fetched .. " of " .. key) end
  feed.queue[#feed.queue + 1] = { type = "append", items = { { id = "md-e", kind = "assistant", text = "one more" } } }
  feed:flush()
  check(reader_text() == "whole 1 of " .. keys[1], "a new reply writes the whole conversation again: " .. reader_text())
  feed.queue[#feed.queue + 1] = { type = "reset", items = {} }
  feed:flush()
  check(reader_text() == "whole 2 of " .. keys[1], "and a /clear starts it over: " .. reader_text())
  titan.config.reader_whole = nil
  check(not (function() titan.read(); return Reader.whole end)(), "reader_whole unset is one reply at a time outside neorex")
  Reader.whole = false
  Reader.cmd = "titan-no-such-reader"
  titan.read()
  wait(3000, function() return (notices[#notices] or ""):find("mddog", 1, true) ~= nil end)
  check((notices[#notices] or ""):find("mddog", 1, true) ~= nil, "without mddog, it says where to get it: " .. tostring(notices[#notices]))
  Reader.cmd = cmd_was
  Reader.following = false
  for k, v in pairs(env) do vim.env[k] = v end
  feed:focus_prompt()
end

-- Files dropped on the prompt: a terminal pastes their paths (escaped or
-- quoted); they're attached, shown above it, and go with the message.
if not flood then
  local dir = vim.fs.dirname(project)
  local notes = dir .. "/my notes.txt"
  vim.fn.writefile({ "hi" }, notes)
  local png = dir .. "/shot.png"
  local dropped = "'" .. png .. "' " .. notes:gsub(" ", "\\ ")
  vim.api.nvim_set_current_win(vim.fn.win_findbuf(feed.prompt)[1])
  vim.paste({ dropped }, -1)
  check(feed.attached and #feed.attached == 2 and feed.attached[1] == png and feed.attached[2] == notes, "a drop's paths are attached: " .. vim.inspect(feed.attached))
  check(table.concat(vim.api.nvim_buf_get_lines(feed.prompt, 0, -1, false)) == "", "not typed into the prompt")
  local function above()
    for _, m in ipairs(vim.api.nvim_buf_get_extmarks(feed.prompt, -1, 0, -1, { details = true })) do
      for _, l in ipairs(m[4].virt_lines or {}) do
        if l[1][1]:find("📎", 1, true) then return l[1][1] end
      end
    end
    return ""
  end
  check(above():find("📎 shot.png · my notes.txt", 1, true) ~= nil, "they show above the prompt: " .. above())
  local pbar = vim.wo[vim.fn.win_findbuf(feed.prompt)[1]].winbar
  check(pbar:find("📎 shot.png · my notes.txt (<M-x> removes)", 1, true) ~= nil, "and in the prompt's bar: " .. pbar)
  vim.paste({ "look at these" }, -1)
  check(table.concat(vim.api.nvim_buf_get_lines(feed.prompt, 0, -1, false)):find("look at these", 1, true) ~= nil, "an ordinary paste is still text")
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<M-x>", true, false, true), "x", false)
  check(feed.attached == nil and above() == "" and not vim.wo[vim.fn.win_findbuf(feed.prompt)[1]].winbar:find("📎", 1, true), "<M-x> removes them, from the bar too")
  -- A copied picture: a terminal pastes nothing, <C-v> attaches it. The
  -- clipboard here is the person's own: a stand-in for it.
  local Drop = require("titan.drop")
  local real = Drop.clipboard_image
  Drop.clipboard_image = function() return png end
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<C-v>", true, false, true), "x", false)
  check(feed.attached and #feed.attached == 1 and feed.attached[1] == png, "<C-v> attaches a copied picture: " .. vim.inspect(feed.attached))
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<M-x>", true, false, true), "x", false)
  Drop.clipboard_image = function() return nil end
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<C-v>", true, false, true), "x", false)
  check(feed.attached == nil and vim.api.nvim_get_mode().mode == "\22", "with no picture copied, <C-v> attaches nothing and does what it always does: " .. vim.api.nvim_get_mode().mode)
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<Esc>", true, false, true), "x", false)
  -- Cmd+V, which reaches Neovim in Neovide: a picture too, else the text.
  Drop.clipboard_image = function() return png end
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<D-v>", true, false, true), "x", false)
  check(feed.attached and #feed.attached == 1 and feed.attached[1] == png, "Cmd+V attaches a copied picture: " .. vim.inspect(feed.attached))
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<M-x>", true, false, true), "x", false)
  Drop.clipboard_image = function() return nil end
  local real_text = Drop.clipboard_text
  Drop.clipboard_text = function() return { " and this" } end
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("A<D-v><Esc>", true, false, true), "x", false)
  Drop.clipboard_text = real_text
  local typed = table.concat(vim.api.nvim_buf_get_lines(feed.prompt, 0, -1, false))
  check(feed.attached == nil and typed:find("look at these and this", 1, true) ~= nil, "with no picture, Cmd+V pastes the text: " .. typed)
  Drop.clipboard_image = real
  vim.paste({ dropped }, -1)
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<C-s>", true, false, true), "x", false)
  local function feed_text() return table.concat(vim.api.nvim_buf_get_lines(feed.buf, 0, -1, false), "\n") end
  check(wait(10000, function() return feed_text():find("> 📎 shot.png · my notes.txt", 1, true) ~= nil end), "sent, the message shows what it carried: " .. feed_text():sub(-200))
  check(feed.attached == nil and above() == "", "and the prompt has none left")
  local log = dir .. "/log"
  local function got()
    for _, line in ipairs(vim.fn.readfile(log)) do
      if line:find('"type": "image"', 1, true) and line:find("Attached files:", 1, true) and line:find("my notes.txt", 1, true) then return true end
    end
  end
  check(wait(10000, got), "Claude gets the picture as one, and the file's path to read")
  check(wait(10000, function() return feed.status and feed.status.state ~= "working" end), "that turn ends")
  feed:focus_prompt()
end

-- The background session's turn ends: a notice, news in the list, ⚑/● in the statusline.
C:request({ op = "send", session = keys[2], text = "in the background" })
check(wait(10000, function()
  for _, n in ipairs(notices) do if n:find("S2 finished", 1, true) then return true end end
end), "a background turn ending gives a notice")
check(wait(2000, function() return titan.statusline():find("● 1", 1, true) ~= nil end), "statusline counts the news: " .. titan.statusline())
for _, n in ipairs(notices) do check(not n:find("S1 finished", 1, true), "no notice for the session in view") end

-- The inbox has the finished one; c clears it there.
vim.cmd("stopinsert")
vim.cmd("Titan inbox")
local ibuf = vim.fn.bufnr("titan://inbox")
local function itext() return table.concat(vim.api.nvim_buf_get_lines(ibuf, 0, -1, false), "\n") end
check(wait(3000, function() return itext():find("finished   S2", 1, true) ~= nil end), ":Titan inbox lists the finished session: " .. itext())
vim.api.nvim_win_set_cursor(0, { 3, 0 })
vim.api.nvim_feedkeys("c", "x", false)
check(wait(3000, function() return itext():find("Nothing needs you.", 1, true) ~= nil end), "c clears it from the inbox")
vim.cmd("close")
C:request({ op = "send", session = keys[2], text = "news again" })
check(wait(10000, function() return titan.statusline():find("● 1", 1, true) ~= nil end), "news again")

titan.next()
check(vim.api.nvim_get_current_buf() == C.feeds[keys[2]].prompt, ":Titan next opens the one with news")
check(wait(2000, function() return titan.statusline() == "" end), "looking at it clears the news")

-- Switching sessions from the prompt reuses the two windows; close leaves one.
local wins = #vim.api.nvim_tabpage_list_wins(0)
titan.open(keys[1])
titan.open(keys[2])
check(#vim.api.nvim_tabpage_list_wins(0) == wins, "switching sessions reuses the feed and prompt windows: " .. #vim.api.nvim_tabpage_list_wins(0) .. " vs " .. wins)
-- A terminal opened beside a session hides when the tab shows another
-- session, and comes back, still running, with its own.
do
  vim.api.nvim_set_current_win(vim.fn.win_findbuf(C.feeds[keys[2]].buf)[1])
  vim.cmd("botright vertical 40split | terminal")
  local term = vim.api.nvim_get_current_buf()
  local job = vim.b[term].terminal_job_id
  check(vim.b[term].titan_owner == keys[2], "a terminal opened beside a session belongs to it: " .. tostring(vim.b[term].titan_owner))
  titan.open(keys[1])
  check(#vim.fn.win_findbuf(term) == 0 and #vim.api.nvim_tabpage_list_wins(0) == wins, "it hides when the tab shows another session")
  titan.open(keys[2])
  local back = vim.fn.win_findbuf(term)
  check(#back == 1 and vim.api.nvim_win_get_width(back[1]) == 40 and vim.fn.jobwait({ job }, 0)[1] == -1,
    "and comes back with its own, the same size, still running")
  check(vim.api.nvim_get_current_buf() == C.feeds[keys[2]].prompt, "with the prompt still focused")
  vim.api.nvim_win_close(back[1], true)
  vim.fn.jobstop(job)
end
local feedwins = vim.fn.win_findbuf(C.feeds[keys[2]].buf)
check(#feedwins == 1 and #vim.fn.win_findbuf(C.feeds[keys[2]].prompt) == 1, "the session shows once, with its prompt")
vim.ui.select = function(items, _, done) done(items[1]) end
vim.cmd("tab Titan")
check(#vim.api.nvim_list_tabpages() == 2 and #vim.api.nvim_tabpage_list_wins(0) == 2, ":tab Titan opens the session in a new tab, with its prompt")
vim.cmd("Titan close")
check(#vim.fn.win_findbuf(C.feeds[keys[1]] and C.feeds[keys[1]].buf or -1) + #vim.fn.win_findbuf(C.feeds[keys[2]] and C.feeds[keys[2]].buf or -1) <= 1, ":Titan close closes the feed in view")
vim.cmd("silent! tabonly")
-- Closing the list without picking takes the place made for it away again:
-- the tab, or under neorex the pane.
vim.ui.select = function(_, _, done) done(nil) end
local nwins = #vim.api.nvim_tabpage_list_wins(0)
vim.cmd("tab Titan")
check(wait(1000, function() return #vim.api.nvim_list_tabpages() == 1 end), ":tab Titan closed without picking leaves no empty tab")
vim.g.neorex = true
vim.cmd("tab Titan")
check(wait(1000, function() return #vim.api.nvim_tabpage_list_wins(0) == nwins end) and #vim.api.nvim_list_tabpages() == 1,
  "under neorex, no empty pane: " .. #vim.api.nvim_tabpage_list_wins(0) .. " windows of " .. nwins)
-- Picking another session there opens it in the new pane, with a prompt of
-- its own, and the session in view stays.
titan.open(keys[1])
vim.ui.select = function(items, _, done)
  for _, s in ipairs(items) do if s.key == keys[2] then return done(s) end end
end
vim.cmd("tab Titan")
local function shown(b) return #vim.fn.win_findbuf(b) end
local f1, f2 = C.feeds[keys[1]], C.feeds[keys[2]]
check(wait(1000, function() return shown(f2.buf) == 1 end) and shown(f1.buf) == 1 and shown(f1.prompt) == 1 and shown(f2.prompt) == 1
  and #vim.api.nvim_list_tabpages() == 1 and vim.api.nvim_get_current_buf() == f2.prompt,
  "under neorex :tab Titan opens the session in its own pane beside the one in view, each with its prompt: "
  .. vim.inspect({ f1 = shown(f1.buf), p1 = shown(f1.prompt), f2 = shown(f2.buf), p2 = shown(f2.prompt), tabs = #vim.api.nvim_list_tabpages(),
    cur = vim.api.nvim_buf_get_name(vim.api.nvim_get_current_buf()), wins = vim.tbl_map(function(w) return vim.api.nvim_buf_get_name(vim.api.nvim_win_get_buf(w)) end, vim.api.nvim_list_wins()) }))
vim.cmd("stopinsert")
for _, w in ipairs(vim.fn.win_findbuf(f2.prompt)) do vim.api.nvim_win_close(w, true) end
for _, w in ipairs(vim.fn.win_findbuf(f2.buf)) do vim.api.nvim_win_close(w, true) end
vim.g.neorex = nil
-- Under neorex the sessions and the Spaces are listed in Rex's palette
-- (neorex.ui.select), whatever vim.ui.select is, with Rex's own row parts.
do
  local asked, saved_spaces = {}, C.spaces
  package.loaded["neorex.ui"] = { select = function(items, opts, done) asked[#asked + 1] = { items = items, opts = opts }; done(nil) end }
  vim.ui.select = function() asked[#asked + 1] = "vim.ui.select" end
  vim.g.neorex = true
  titan.pick()
  C.spaces = { { id = "sp1", name = "dark-mode", goal = "A dark theme", state = "working" } }
  titan.spaces()
  local s, sp = asked[1], asked[2]
  check(type(s) == "table" and s.opts.rex and s.opts.rex.title(s.items[1]) ~= nil
    and type(sp) == "table" and sp.opts.rex.title(sp.items[1]) == "dark-mode" and sp.opts.rex.subtitle(sp.items[1]) == "A dark theme"
    and sp.opts.rex.detail(sp.items[1]) == "working",
    "under neorex :Titan and :Titan spaces list in Rex's palette: " .. vim.inspect(vim.tbl_map(function(a) return type(a) == "table" and a.opts.prompt or a end, asked)))
  vim.g.neorex = nil
  asked = {}
  titan.pick()
  check(asked[1] == "vim.ui.select", "elsewhere, in vim.ui.select: " .. vim.inspect(asked))
  package.loaded["neorex.ui"], C.spaces = nil, saved_spaces
end
vim.ui.select = function(items, _, done) done(items[1]) end
titan.open(keys[2])
-- Another session opened in the same windows, then closed: the window
-- falls back to the first one's feed, which gets its prompt back.
titan.open(keys[1])
vim.cmd("Titan close")
check(#vim.fn.win_findbuf(C.feeds[keys[2]].buf) == 1 and #vim.fn.win_findbuf(C.feeds[keys[2]].prompt) == 1
  and vim.api.nvim_get_current_buf() == C.feeds[keys[2]].prompt, "after :Titan close, the feed left in view has its prompt again")
-- Its prompt window closed by hand: i in the feed brings it back.
vim.api.nvim_win_close(vim.fn.win_findbuf(C.feeds[keys[2]].prompt)[1], true)
vim.api.nvim_set_current_win(vim.fn.win_findbuf(C.feeds[keys[2]].buf)[1])
vim.api.nvim_feedkeys("i", "x", false)
vim.cmd("stopinsert")
check(#vim.fn.win_findbuf(C.feeds[keys[2]].prompt) == 1, "i in a feed without its prompt brings the prompt back")

-- A notification clicked: titand says show, and the session opens here.
titan.open(keys[1])
C:request({ op = "show", session = keys[2] })
check(wait(3000, function() return vim.api.nvim_get_current_buf() == C.feeds[keys[2]].prompt end), "a clicked notification opens its session")

-- The prompt completes @files and /commands; :Titan model and effort reach the session.
do
  local f = C.feeds[keys[2]]
  check(wait(3000, function() return f.files and #f.files > 0 and f.commands and #f.commands > 0 end), "the prompt's completions load")
  local omni = require("titan.feed").omnifunc
  vim.api.nvim_set_current_win(vim.fn.win_findbuf(f.prompt)[1])
  vim.api.nvim_buf_set_lines(f.prompt, 0, -1, false, { "see @sett" })
  vim.api.nvim_win_set_cursor(0, { 1, 9 })
  check(omni(1, "") == 4, "@ starts a mention")
  check(vim.tbl_contains(omni(0, "@sett"), "@config/settings.yaml"), "@ completes the folder's files: " .. vim.inspect(omni(0, "@sett")))
  vim.api.nvim_buf_set_lines(f.prompt, 0, -1, false, { "/comp" })
  vim.api.nvim_win_set_cursor(0, { 1, 5 })
  local slash = omni(0, "/comp")
  check(omni(1, "") == 0 and #slash == 1 and slash[1].word == "/compact", "/ completes the slash commands: " .. vim.inspect(slash))
  vim.api.nvim_buf_set_lines(f.prompt, 0, -1, false, {})
  vim.cmd("Titan effort high")
  check(wait(3000, function() return (f.status or {}).effort == "high" end), ":Titan effort sets it: " .. vim.inspect(f.status and f.status.effort))
  vim.cmd("Titan rename Faster search")
  check(wait(3000, function()
    local listed = vim.tbl_filter(function(s) return s.key == keys[2] end, C.sessions)[1]
    return (f.status or {}).title == "Faster search" and listed and listed.title == "Faster search"
  end), ":Titan rename renames it, in the feed and the list: " .. vim.inspect(f.status and f.status.title))
  check(vim.api.nvim_buf_get_name(f.buf):find("Faster search", 1, true) ~= nil, "and its buffer: " .. vim.api.nvim_buf_get_name(f.buf))
  check(vim.wo[vim.fn.win_findbuf(f.buf)[1]].winbar:find("· Faster search ·", 1, true) ~= nil, "and the feed's bar")
  vim.cmd("Titan rename S2")
  check(wait(3000, function() return (f.status or {}).title == "S2" end), "and back, for the checks below")
  vim.cmd("Titan model sonnet")
  check(wait(3000, function() return tostring((f.status or {}).model):find("sonnet") ~= nil end), ":Titan model sets it: " .. tostring(f.status and f.status.model))

  -- An edit Claude asks to make opens by itself, the whole file now and
  -- after, side by side; d there denies it and closes the tab, D on the feed
  -- opens it again, and it closes by itself once the request is answered.
  local path = project .. "/config/settings.yaml"
  local edit = { id = 99999, rev = 1, kind = "permission", request_id = "r1", name = "Edit",
    text = "edit", status = "pending", path = path, old = "sessions: opt-in", new = "sessions: always" }
  local function ntabs() return #vim.api.nvim_list_tabpages() end
  local tabs = ntabs()
  f:receive({ type = "append", session = keys[2], t = 0, items = { edit } })
  check(wait(2000, function() return ntabs() == tabs + 1 end), "an edit opens its change by itself")
  local wins = vim.api.nvim_tabpage_list_wins(0)
  local after = #wins == 2 and table.concat(vim.api.nvim_buf_get_lines(vim.api.nvim_win_get_buf(wins[2]), 0, -1, false), "\n") or ""
  check(vim.wo[wins[1]].diff and after:find("sessions: always", 1, true) ~= nil and after:find("version: 1", 1, true) ~= nil
    and vim.wo[wins[2]].winbar:find("a allow", 1, true) ~= nil, "the whole file now and after, side by side, with its keys: " .. after)
  local sent
  local request = f.request
  f.request = function(self, op) sent = op; return request(self, op) end
  vim.api.nvim_feedkeys("d", "x", false)
  f.request = nil
  check(ntabs() == tabs and sent and sent.op == "deny" and sent.request_id == "r1", "d there denies it and closes the tab: " .. vim.inspect(sent))
  vim.cmd("stopinsert")
  vim.api.nvim_set_current_win(vim.fn.win_findbuf(f.buf)[1])
  local lines = vim.api.nvim_buf_get_lines(f.buf, 0, -1, false)
  for n = #lines, 1, -1 do if lines[n]:find("D diff", 1, true) then vim.api.nvim_win_set_cursor(0, { n, 0 }) break end end
  vim.api.nvim_feedkeys("D", "x", false)
  check(ntabs() == tabs + 1, "D on the feed opens it again")
  f:receive({ type = "update", session = keys[2], t = 0, items = { vim.tbl_extend("force", edit, { rev = 2, status = "denied" }) } })
  check(wait(2000, function() return ntabs() == tabs end), "it closes once the request is answered")

  -- If the person's config breaks while the change opens (an autocmd that
  -- errors), no half-made tab is left, and it says why once.
  local broken = vim.api.nvim_create_autocmd("BufEnter", { callback = function() error("a broken autocmd") end })
  notices = {}
  f:receive({ type = "append", session = keys[2], t = 0, items = { vim.tbl_extend("force", edit, { id = 99997, request_id = "r3" }) } })
  local said = function()
    for _, n in ipairs(notices) do if n:find("couldn't show the change", 1, true) then return true end end
  end
  check(wait(2000, said) and ntabs() == tabs, "a change that can't open leaves no empty tab, and says why: " .. vim.inspect(notices))
  vim.api.nvim_del_autocmd(broken)
  f:receive({ type = "update", session = keys[2], t = 0, items = { vim.tbl_extend("force", edit, { id = 99997, request_id = "r3", rev = 2, status = "denied" }) } })

  -- Under neorex (one tab page, each window a Rex pane) the change opens in
  -- two panes beside the feed instead, and d closes them; neorex = false
  -- or plain Neovim (kitty) keeps the tab.
  check(not require("titan").neorex(), "without neorex, its settings are off")
  vim.g.neorex = true
  check(require("titan").neorex(), "under neorex they are on")
  local nwins = #vim.api.nvim_tabpage_list_wins(0)
  local neo = vim.tbl_extend("force", edit, { id = 99996, request_id = "r4" })
  f:receive({ type = "append", session = keys[2], t = 0, items = { neo } })
  check(wait(2000, function() return #vim.api.nvim_tabpage_list_wins(0) == nwins + 2 end) and ntabs() == tabs,
    "under neorex the change opens in two panes, no tab: " .. #vim.api.nvim_tabpage_list_wins(0) .. " windows, " .. ntabs() .. " tabs")
  local cur = vim.api.nvim_get_current_win()
  check(vim.wo[cur].diff and vim.wo[cur].winbar:find("a allow", 1, true) ~= nil, "side by side, with its keys")
  sent = nil
  f.request = function(self, op) sent = op; return request(self, op) end
  vim.api.nvim_feedkeys("d", "x", false)
  f.request = nil
  check(#vim.api.nvim_tabpage_list_wins(0) == nwins and sent and sent.request_id == "r4", "d denies it and closes both panes: " .. #vim.api.nvim_tabpage_list_wins(0))
  vim.cmd("stopinsert")
  -- Rex gives focus back to the feed's pane after its palette closes: the
  -- prompt keeps it.
  f:focus_prompt()
  local pwin = vim.api.nvim_get_current_win()
  vim.api.nvim_set_current_win(vim.fn.win_findbuf(f.buf)[1])
  check(wait(1000, function() return vim.api.nvim_get_current_win() == pwin end), "under neorex the prompt keeps focus when Rex hands it back to the feed")
  vim.wait(50)
  vim.api.nvim_set_current_win(vim.fn.win_findbuf(f.buf)[1])
  vim.wait(100)
  check(vim.api.nvim_get_current_win() ~= pwin, "once, so moving to the feed by hand later stays there")
  vim.cmd("stopinsert")
  require("titan").config.neorex = false
  check(not require("titan").neorex(), "neorex = false turns them off")
  require("titan").config.neorex = true
  vim.g.neorex = nil
  f:receive({ type = "update", session = keys[2], t = 0, items = { vim.tbl_extend("force", neo, { rev = 2, status = "denied" }) } })

  -- Under neorex a session's pane is mddog: a Rex pane above the feed's,
  -- whose window closes; its file the whole conversation, then the reply
  -- being written; another session in that prompt closes it.
  do
    local View, Reader = require("titan.view"), require("titan.reader")
    local saved = { run = View.run, rex = View.rex, cmd = Reader.cmd, block = vim.env.REX_BLOCK, every = View.every }
    local calls = {}
    View.rex = function() return "rex" end
    View.every = 50
    Reader.cmd = "nvim"
    vim.env.REX_BLOCK = "block:me"
    local answer = dofile(vim.fs.dirname(debug.getinfo(1, "S").source:sub(2)) .. "/fake_rex.lua")(calls)
    -- With `done`, the answer goes to it, as run.lua does (at once here).
    View.run = function(argv, done)
      local out = answer(argv)
      if done then done(out) end
      return out
    end
    local function called(argv)
      return function() return vim.iter(calls):any(function(c) return vim.deep_equal(c, argv) end) end
    end
    vim.g.neorex = true
    local g = C.feeds[keys[2]]
    titan.open(keys[2])
    check(wait(3000, function() return View.panes[keys[2]] ~= nil and #vim.fn.win_findbuf(g.buf) == 0 end) and #vim.fn.win_findbuf(g.prompt) == 1,
      "under neorex the session opens in mddog in the feed's place, its prompt kept: " .. vim.inspect(View.panes))
    local split
    for _, c in ipairs(calls) do if c[2] == "split" then split = table.concat(c, " ") end end
    check(split and split:find("-b block:S2", 1, true) and split:find("--split above --ratio 75", 1, true) and split:find(View.file(keys[2]), 1, true),
      "the mddog pane opens above the feed's, on the session's file: " .. tostring(split))
    -- The prompt's old pane closes and Rex hands focus to mddog: focus goes
    -- back to the prompt, now in the feed's pane, so keys reach Neovim.
    check(wait(1000, function()
      for _, c in ipairs(calls) do if c[2] == "focus" and c[3] == "block:S2" then return true end end
    end), "the prompt's pane is focused after, not mddog's")
    -- <M-b> in the prompt shows mddog's end too.
    do
      local mdd = View.panes[keys[2]]
      vim.api.nvim_set_current_win(vim.fn.win_findbuf(g.prompt)[1])
      local before = #calls
      vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<M-b>", true, false, true), "x", false)
      local sent = false
      for i = before + 1, #calls do
        local c = calls[i]
        if c[2] == "send" and c[4] == mdd and c[5] == "G" then sent = true end
      end
      check(sent, "<M-b> in the prompt sends mddog to its end")
    end
    -- A window split from the prompt goes beside the mddog pane, not into
    -- the prompt's small one.
    do
      local mdd, pwin = View.panes[keys[2]], vim.fn.win_findbuf(g.prompt)[1]
      vim.api.nvim_set_current_win(pwin)
      vim.o.splitright = true
      vim.cmd("vsplit")
      local new = vim.api.nvim_get_current_win()
      local want = { "rex", "move", "block:win" .. new, "right", mdd }
      check(wait(2000, called(want)), "a window split from the prompt moves beside the session's mddog pane: " .. vim.inspect(want))
      local focus = { "rex", "focus", "block:win" .. new }
      check(wait(1000, called(focus)), "and has Rex's focus, so its keys (the inbox's a, A) go to it")
      vim.api.nvim_win_close(new, true)
      vim.api.nvim_set_current_win(pwin)
    end
    local function file() return table.concat(vim.fn.readfile(View.file(keys[2])), "\n") end
    check(wait(3000, function() return View.base[keys[2]] ~= nil and file() == table.concat(vim.split(View.base[keys[2]], "\n"), "\n"):gsub("\n$", "") end),
      "its file is the whole conversation: " .. file():sub(1, 60))
    local whole = View.base[keys[2]]
    g.queue[#g.queue + 1] = { type = "stream", text = "being written" }
    g:flush()
    check(wait(1000, function() return file() == View.with_live(whole, "being written") end), "the reply being written shows at its end: " .. file():sub(-60))
    -- A question Claude asks shows in full at the end of the pane while
    -- it's asked (Rex's palette cuts long lines), and goes once answered.
    do
      local long = ("a long description that Rex's palette would cut "):rep(4)
      local saved_select, picked = vim.ui.select, nil
      vim.ui.select = function(_, _, on) picked = on end
      local answered = false
      require("titan.questions").ask({ { header = "Include how", question = "How should it come in?",
        options = { { label = "Forks", description = long }, { label = "Copy" } } } }, function() answered = true end, keys[2])
      check(file():find("## Claude asks", 1, true) ~= nil and file():find(long, 1, true) ~= nil
        and file():find("**Include how** · How should it come in?", 1, true) ~= nil and file():find("2. **Copy**", 1, true) ~= nil,
        "a question shows in full in the session's pane while asked: " .. file():sub(-200))
      picked(nil)
      check(answered and file():find("## Claude asks", 1, true) == nil and file() == View.with_live(whole, "being written"),
        "and goes once answered or left: " .. file():sub(-80))
      vim.ui.select = saved_select
    end
    -- A permission waiting shows in full at the end of the pane too (the
    -- prompt's bar and Rex's palette cut it), <M-g> goes there, and it goes
    -- once answered.
    do
      local script = "for f in $(ls src); do\n  echo \"checking $f with a long line Rex would cut short\"\ndone"
      local item = { id = "perm-x", kind = "permission", status = "pending", name = "Bash", command = script,
        description = "Checks each file", request_id = "req-x" }
      g.queue[#g.queue + 1] = { type = "append", items = { item } }
      g:flush()
      check(wait(1000, function() return file():find("## Bash wants", 1, true) ~= nil and file():find(script, 1, true) ~= nil end)
        and file():find("Checks each file", 1, true) ~= nil, "a permission waiting shows whole in the session's pane: " .. file():sub(-200))
      local mdd = View.panes[keys[2]]
      vim.api.nvim_set_current_win(vim.fn.win_findbuf(g.prompt)[1])
      local before = #calls
      vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<M-g>", true, false, true), "x", false)
      local sent = false
      for i = before + 1, #calls do
        if calls[i][2] == "send" and calls[i][4] == mdd and calls[i][5] == "G" then sent = true end
      end
      check(sent, "<M-g> in the prompt shows it, at mddog's end")
      g.queue[#g.queue + 1] = { type = "update", items = { vim.tbl_extend("force", item, { status = "allowed" }) } }
      g:flush()
      check(wait(1000, function() return file():find("## Bash wants", 1, true) == nil end), "and goes once answered: " .. file():sub(-80))
    end
    -- A split made from a picker's float over the prompt (snacks opens a
    -- file so) is from the prompt: beside mddog too.
    do
      local mdd, pwin = View.panes[keys[2]], vim.fn.win_findbuf(g.prompt)[1]
      vim.api.nvim_set_current_win(pwin)
      local float = vim.api.nvim_open_win(vim.api.nvim_create_buf(false, true), true, { relative = "editor", row = 1, col = 1, width = 10, height = 2 })
      local new = vim.api.nvim_open_win(vim.api.nvim_create_buf(false, true), true, { split = "right", win = pwin })
      local want = { "rex", "move", "block:win" .. new, "right", mdd }
      check(wait(2000, called(want)), "a split made from a picker over the prompt moves beside mddog too: " .. vim.inspect(want))
      vim.api.nvim_win_close(new, true)
      vim.api.nvim_win_close(float, true)
      vim.api.nvim_set_current_win(pwin)
    end
    -- A file opened in the prompt's window (:e, a picker) leaves the prompt
    -- there and opens in a window of its own, beside mddog.
    do
      local mdd, pwin = View.panes[keys[2]], vim.fn.win_findbuf(g.prompt)[1]
      vim.api.nvim_set_current_win(pwin)
      local path = project .. "/config/settings.yaml"
      vim.cmd("edit " .. vim.fn.fnameescape(path))
      local fwin
      check(wait(2000, function()
        fwin = vim.fn.win_findbuf(vim.fn.bufnr(path))[1]
        return vim.api.nvim_win_get_buf(pwin) == g.prompt and fwin ~= nil and fwin ~= pwin
      end), "a file opened in the prompt's window opens beside it, the prompt kept")
      check(vim.wo[fwin].winbar == "" and vim.wo[fwin].winfixheight == false, "without the prompt's bar or height: " .. vim.wo[fwin].winbar)
      local want = { "rex", "move", "block:win" .. fwin, "right", mdd }
      check(wait(2000, called(want)), "and moves beside mddog: " .. vim.inspect(want))
      vim.api.nvim_win_close(fwin, true)
      vim.api.nvim_set_current_win(pwin)
    end
    vim.cmd("stopinsert")
    local was, from = View.panes[keys[2]], #calls
    titan.open(keys[1])
    check(wait(3000, function() return View.panes[keys[2]] == nil and View.panes[keys[1]] ~= nil end),
      "another session in that prompt closes its mddog pane and opens its own: " .. vim.inspect(View.panes))
    -- In the old pane's place: split from it, which closes after, so a
    -- window beside it (a Space's note) doesn't grow into its place.
    local split_at, close_at
    for i = from + 1, #calls do
      local c = calls[i]
      if c[2] == "split" and not split_at then split_at = i; split = table.concat(c, " ") end
      if c[2] == "block" and c[3] == "close" and c[4] == was then close_at = close_at or i end
    end
    check(split_at and close_at and split_at < close_at and split:find("-b " .. was, 1, true),
      "the new pane is split from the old one, which closes after: " .. tostring(split) .. " " .. tostring(split_at) .. "<" .. tostring(close_at))
    -- A Space's note beside mddog hides with its session, and comes back
    -- beside mddog with it.
    do
      local spaces = C.spaces
      C.spaces = { { id = "n1", name = "one", agent = keys[1] } }
      vim.api.nvim_set_current_win(vim.fn.win_findbuf(C.feeds[keys[1]].prompt)[1])
      vim.cmd("vsplit " .. vim.fn.fnameescape(project .. "/note.md"))
      local note = vim.api.nvim_get_current_buf()
      vim.b[note].titan_note = "n1"
      titan.open(keys[2])
      check(wait(3000, function() return View.panes[keys[2]] ~= nil and #vim.api.nvim_tabpage_list_wins(0) == 1 end)
        and #vim.fn.win_findbuf(note) == 0 and #vim.fn.win_findbuf(g.prompt) == 1,
        "under neorex a Space's note hides when another session shows: " .. #vim.api.nvim_tabpage_list_wins(0) .. " windows")
      titan.open(keys[1])
      check(wait(3000, function() return #vim.fn.win_findbuf(note) == 1 end), "and comes back with its own")
      local nwin = vim.fn.win_findbuf(note)[1]
      local want = { "rex", "move", "block:win" .. nwin, "right", View.panes[keys[1]] }
      check(wait(2000, called(want)), "beside its mddog pane: " .. vim.inspect(want))
      check(vim.api.nvim_get_current_buf() == C.feeds[keys[1]].prompt and vim.wo[nwin].winbar == "", "the prompt still focused, the note without its bar")
      vim.api.nvim_win_close(nwin, true)
      vim.api.nvim_buf_delete(note, { force = true })
      C.spaces = spaces
    end
    vim.cmd("stopinsert")
    View.close_all()
    vim.g.neorex = nil
    View.run, View.rex, Reader.cmd, vim.env.REX_BLOCK, View.every = saved.run, saved.rex, saved.cmd, saved.block, saved.every
    titan.open(keys[2])
    vim.cmd("stopinsert")
  end

  -- A command Claude asks to run shows whole in the feed, and in short in
  -- the prompt's bar, so the answer is to the command and not its summary.
  local run = { id = 99998, rev = 1, kind = "permission", request_id = "r2", name = "Bash", status = "pending",
    text = "wants to run cd ~/dotfiles && git push…", description = "Push main in both repos",
    command = "cd ~/dotfiles && git push origin main\ncd ~/personal/titan-gpui && git push origin main" }
  f:receive({ type = "append", session = keys[2], t = 0, items = { run } })
  local function feed_text() return table.concat(vim.api.nvim_buf_get_lines(f.buf, 0, -1, false), "\n") end
  local function prompt_bar() return vim.wo[vim.fn.win_findbuf(f.prompt)[1]].winbar end
  check(wait(2000, function()
    return feed_text():find("⚠ Bash wants to: Push main in both repos\n      cd ~/dotfiles && git push origin main\n      cd ~/personal/titan-gpui && git push origin main\n    a allow · A always · d deny", 1, true) ~= nil
  end), "a command waiting shows whole in the feed: " .. feed_text())
  check(prompt_bar():find("Bash wants: cd ~/dotfiles && git push origin main cd ~/personal/titan-g… ·", 1, true) ~= nil
    and prompt_bar():find("<M-a> allow", 1, true) ~= nil, "and in short in the prompt's bar: " .. prompt_bar())
  local function coloured()
    local fw, pw = vim.fn.win_findbuf(f.buf)[1], vim.fn.win_findbuf(f.prompt)[1]
    return vim.wo[fw].winhighlight:find("TitanNeedsYou", 1, true) ~= nil and vim.wo[pw].winhighlight:find("TitanNeedsYou", 1, true) ~= nil
  end
  local colour = vim.api.nvim_get_hl(0, { name = "TitanNeedsYou" })
  check(coloured() and colour.bg ~= nil, "while it waits, both bars take the warning colour: " .. vim.inspect(colour))
  f:receive({ type = "update", session = keys[2], t = 0, items = { vim.tbl_extend("force", run, { rev = 2, status = "denied" }) } })
  check(wait(2000, function()
    return feed_text():find("⚠ Bash: cd ~/dotfiles && git push origin main cd ~/personal/titan-gpui && git push origin main   denied", 1, true) ~= nil
      and not prompt_bar():find("Bash wants", 1, true)
  end), "answered, it is one line again: " .. feed_text())
  check(wait(2000, function() return not coloured() end), "and the bars lose the colour once answered")
end

-- Claude asks two questions: the feed shows each with its options, a asks
-- them in turn, and every answer reaches Claude. One asked later is
-- answered from the inbox, in the person's own words.
if not flood then
  local f = C.feeds[keys[2]]
  local function text() return table.concat(vim.api.nvim_buf_get_lines(f.buf, 0, -1, false), "\n") end
  local function has(what) return text():find(what, 1, true) ~= nil end
  local asked = vim.json.encode({ questions = {
    { question = "Which database?", header = "Storage", multiSelect = false, options = {
      { label = "Postgres", description = "What the others use" }, { label = "SQLite", description = "One file" } } },
    { question = "Which checks?", header = "Checks", multiSelect = true, options = {
      { label = "Unit", description = "" }, { label = "End to end", description = "" } } },
  } })
  C:request({ op = "send", session = keys[2], text = "ask " .. asked })
  check(wait(10000, function() return has("? Storage: Which database?") and has("a answer · d don't answer") end), "a question shows in the feed: " .. text())
  check(has("      2. SQLite  —  One file") and has("? Checks: Which checks?   (pick any)") and has("      1. Unit"), "with its options, and which takes several")
  check(not has("AskUserQuestion"), "not as a permission to allow")
  check(wait(3000, function() return titan.counts().need == 1 end), "it counts as needing you: " .. titan.statusline())

  -- The picker and the input line, scripted: each step sees what is offered.
  local select, input, seen = vim.ui.select, vim.ui.input, {}
  local function pick(want)
    return function(rows, opts)
      for _, r in ipairs(rows) do
        if opts.format_item(r):find(want, 1, true) then return r end
      end
      error("nothing offered like " .. want)
    end
  end
  local steps = { pick("SQLite"), pick("Unit"), pick("Something else"), pick("Done") }
  vim.ui.select = function(rows, opts, done)
    local labels = vim.tbl_map(opts.format_item, rows)
    seen[#seen + 1] = opts.prompt .. " | " .. table.concat(labels, " | ")
    done(table.remove(steps, 1)(rows, opts))
  end
  vim.ui.input = function(_, done) done("a smoke test by hand") end
  vim.api.nvim_set_current_win(vim.fn.win_findbuf(f.buf)[1])
  local lines = vim.api.nvim_buf_get_lines(f.buf, 0, -1, false)
  for n = #lines, 1, -1 do if lines[n]:find("2. SQLite", 1, true) then vim.api.nvim_win_set_cursor(0, { n, 0 }) break end end
  vim.api.nvim_feedkeys("a", "x", false)
  check(wait(10000, function() return has('answered: {"Which checks?": "Unit, a smoke test by hand", "Which database?": "SQLite"}') end),
    "a asks each question and every answer reaches Claude: " .. text() .. vim.inspect(seen))
  check(#seen == 4 and seen[1]:find("Storage: Which database? | Postgres  —  What the others use | SQLite  —  One file | Something else…", 1, true) ~= nil, "one pick: its options and your own words: " .. vim.inspect(seen))
  check(seen[2]:find("(pick any, then Done) | [ ] Unit | [ ] End to end | [ ] Something else… | Done", 1, true) ~= nil
    and seen[4]:find("[x] Unit | [ ] End to end | [x] Something else… a smoke test by hand | Done", 1, true) ~= nil, "several picks: marked as they are picked: " .. vim.inspect(seen))
  check(wait(3000, function() return has("? Storage: Which database?   → SQLite") and has("? Checks: Which checks?   → Unit, a smoke test by hand") end), "the feed says what was answered: " .. text())
  check(not has("a answer · d don't answer"), "and offers no more keys")

  -- One with no options is typed; answered from the inbox with a.
  check(wait(5000, function() return f.status and f.status.state ~= "working" and not f.status.needs_you end), "the turn ended")
  C:request({ op = "send", session = keys[2], text = "ask " .. vim.json.encode({ questions = { { question = "What name?", header = "Name", multiSelect = false, options = {} } } }) })
  vim.cmd("Titan inbox")
  local ibuf = vim.fn.bufnr("titan://inbox")
  local function itext() return table.concat(vim.api.nvim_buf_get_lines(ibuf, 0, -1, false), "\n") end
  check(wait(5000, function() return itext():find("question", 1, true) ~= nil and itext():find("a answer", 1, true) ~= nil end), "the inbox has the question: " .. itext())
  vim.ui.input = function(o, done) seen[#seen + 1] = o.prompt; done("Dark mode") end
  local ilines = vim.api.nvim_buf_get_lines(ibuf, 0, -1, false)
  for n = 1, #ilines do if ilines[n]:find("question", 1, true) then vim.api.nvim_win_set_cursor(0, { n, 0 }) break end end
  vim.api.nvim_feedkeys("a", "x", false)
  check(wait(10000, function() return has('answered: {"What name?": "Dark mode"}') end), "a in the inbox answers it in your own words: " .. text() .. itext())
  check(seen[#seen] == "Name: What name? ", "asked by its header and text: " .. tostring(seen[#seen]))
  vim.cmd("close")
  vim.ui.select, vim.ui.input = select, input
  check(wait(5000, function() return f.status and f.status.state ~= "working" and not f.status.needs_you end), "that turn ended too")
  C:request({ op = "seen", session = keys[2] })

  -- Sending while a question waits keeps the message and asks the question.
  titan.open(keys[2])
  C:request({ op = "send", session = keys[2], text = "ask " .. vim.json.encode({ questions = { { question = "What colour?", header = "Colour", multiSelect = false, options = {} } } }) })
  check(wait(10000, function() return has("? Colour: What colour?") and f.status and f.status.needs_you end), "a question waits")
  vim.ui.input = function(_, done) done("Blue") end
  vim.api.nvim_set_current_win(vim.fn.win_findbuf(f.prompt)[1])
  vim.api.nvim_buf_set_lines(f.prompt, 0, -1, false, { "what's the status?" })
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<C-s>", true, false, true), "x", false)
  check(vim.api.nvim_buf_get_lines(f.prompt, 0, -1, false)[1] == "what's the status?", "sending keeps the message while a question waits")
  check(vim.api.nvim_get_current_buf() == f.buf, "and goes to the question")
  check(wait(10000, function() return has('answered: {"What colour?": "Blue"}') end), "and asks it: " .. text())
  vim.ui.input = input
  check(wait(5000, function() return f.status and f.status.state ~= "working" and not f.status.needs_you end), "that turn ended")

  -- While Claude works, the feed and the prompt show a spinner and the time.
  C:request({ op = "send", session = keys[2], text = "sh nap sleep 1" })
  local function bars() return vim.wo[vim.fn.win_findbuf(f.buf)[1]].winbar .. " | " .. vim.wo[vim.fn.win_findbuf(f.prompt)[1]].winbar end
  check(wait(5000, function() return bars():find("… %d+s") and bars():find("Prompt · [⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]") end), "a spinner shows while it works: " .. bars())
  check(wait(10000, function() return not bars():find("… %d+s") and f.timer == nil end), "and goes when it ends: " .. bars())
  local where = vim.fn.fnamemodify(f.cwd or "", ":~")
  check(where ~= "" and bars():find("Titan · " .. where, 1, true) ~= nil, "the feed's bar shows the session's folder: " .. bars())

  -- Scrolled up, past the last line, the feed shows a button to jump to the
  -- latest; <M-b> jumps there and the button goes.
  do
    local fw = vim.fn.win_findbuf(f.buf)[1]
    vim.api.nvim_win_set_height(fw, 5)
    vim.api.nvim_win_set_cursor(fw, { 1, 0 })
    vim.api.nvim_win_call(fw, function() vim.cmd("normal! zt") end)
    -- Headless, Neovim doesn't tell of a scroll made from code while this
    -- waits (with a screen it does): tell it here.
    vim.api.nvim_exec_autocmds("WinScrolled", {})
    local function button() return f.jumps and f.jumps[fw] and vim.api.nvim_win_is_valid(f.jumps[fw]) end
    check(wait(2000, button), "scrolled up, a button to jump to the latest shows")
    local text = vim.api.nvim_buf_get_lines(vim.api.nvim_win_get_buf(f.jumps[fw]), 0, -1, false)[1]
    check(text:find("Latest", 1, true) and text:find("<M-b>", 1, true), "it says what it does: " .. text)
    vim.api.nvim_set_current_win(vim.fn.win_findbuf(f.prompt)[1])
    vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<M-b>", true, false, true), "x", false)
    check(vim.fn.line("w$", fw) == vim.api.nvim_buf_line_count(f.buf), "<M-b> shows the last line")
    check(wait(2000, function() return not button() end), "and the button goes")
    vim.api.nvim_win_set_cursor(fw, { 1, 0 })
    vim.api.nvim_win_call(fw, function() vim.cmd("normal! zt") end)
    check(wait(2000, button), "scrolled up again, it's back")
    local from = vim.api.nvim_get_current_win()
    vim.api.nvim_set_current_win(f.jumps[fw])
    check(wait(2000, function()
      return vim.fn.line("w$", fw) == vim.api.nvim_buf_line_count(f.buf) and vim.api.nvim_get_current_win() == from
    end), "a click on it jumps too, and leaves you where you were")
    vim.cmd("wincmd =")
  end
  vim.api.nvim_buf_set_lines(f.prompt, 0, -1, false, {})
  C:request({ op = "seen", session = keys[2] })

  -- A session at work is counted in the statusline while it works.
  C:request({ op = "send", session = keys[1], text = "sh nap sleep 1" })
  check(wait(5000, function() return titan.counts().working == 1 and titan.statusline():find("… 1", 1, true) ~= nil end), "the statusline counts a working session: " .. titan.statusline())
  check(wait(10000, function() return titan.counts().working == 0 end), "until it ends: " .. titan.statusline())
  C:request({ op = "seen", session = keys[1] })
end

-- Export, share, and carry on from a shared copy.
do
  titan.open(keys[2])
  local tabs = #vim.api.nvim_list_tabpages()
  vim.cmd("Titan share")
  check(wait(3000, function() return #vim.api.nvim_list_tabpages() == tabs + 1 end), ":Titan share opens the cleaned copy")
  local text = table.concat(vim.api.nvim_buf_get_lines(0, 0, -1, false), "\n")
  check(text:find("A cleaned copy of a Claude session", 1, true) ~= nil and text:find("# S2", 1, true) ~= nil, "it is the cleaned copy")
  local file = project .. "/../shared.md"
  vim.cmd("silent write " .. vim.fn.fnameescape(file))
  vim.cmd("tabclose")
  -- Under neorex (one tab page) it opens in a pane beside instead.
  for _, b in ipairs(vim.api.nvim_list_bufs()) do
    if vim.api.nvim_buf_get_name(b):find("%-shared%.md$") then vim.api.nvim_buf_delete(b, { force = true }) end
  end
  vim.g.neorex = true
  local nw = #vim.api.nvim_tabpage_list_wins(0)
  vim.cmd("Titan share")
  check(wait(3000, function() return #vim.api.nvim_tabpage_list_wins(0) == nw + 1 end) and #vim.api.nvim_list_tabpages() == tabs,
    "under neorex :Titan share opens a pane beside, no tab: " .. #vim.api.nvim_tabpage_list_wins(0) .. " windows, " .. #vim.api.nvim_list_tabpages() .. " tabs")
  vim.api.nvim_buf_delete(0, { force = true })
  vim.g.neorex = nil
  local count = #C.sessions
  vim.cmd("cd " .. vim.fn.fnameescape(project))
  vim.cmd("Titan continue " .. vim.fn.fnameescape(file))
  check(wait(3000, function() return #C.sessions == count + 1 end), ":Titan continue makes a new session")
  local f = C.feeds[C.sessions[#C.sessions].key] or (function() for k, fd in pairs(C.feeds) do if k ~= keys[1] and k ~= keys[2] then return fd end end end)()
  check(f and vim.api.nvim_buf_get_lines(f.prompt, 0, 1, false)[1]:find("^Carry on from this session") ~= nil, "its first message waits in the prompt, unsent")
  for k in pairs(C.feeds) do
    if k ~= keys[1] and k ~= keys[2] then C:request({ op = "end", session = k }); C.feeds[k]:close(); C.feeds[k] = nil end
  end
  check(wait(3000, function() return #C.sessions == count end), "ended again")
  -- :Titan end under neorex asks in Rex's palette: closed or "Keep it", the
  -- session stays; "End it" ends it in titand.
  local key
  C:request({ op = "new", cwd = project, title = "to end" }, function(m) key = m.session end)
  check(wait(3000, function() return key and #C.sessions == count + 1 end), "a session to end")
  titan.open(key)
  local select_was, answer, asked = vim.ui.select, nil, {}
  vim.ui.select = function() asked[#asked + 1] = "vim.ui.select" end
  package.loaded["neorex.ui"] = { select = function(_, _, done) asked[#asked + 1] = "Rex"; done(answer) end }
  vim.g.neorex = true
  vim.cmd("Titan end")
  answer = "Keep it"
  vim.cmd("Titan end")
  vim.wait(300)
  check(vim.deep_equal(asked, { "Rex", "Rex" }) and #C.sessions == count + 1 and C.feeds[key] ~= nil,
    "under neorex :Titan end asks in Rex's palette; closed or \"Keep it\", the session stays: " .. vim.inspect(asked))
  answer = "End it"
  vim.cmd("Titan end")
  check(wait(3000, function() return #C.sessions == count end) and C.feeds[key] == nil, "\"End it\" there ends it")
  vim.ui.select, package.loaded["neorex.ui"], vim.g.neorex = select_was, nil, nil
  titan.open(keys[2])
end

-- The list, as :Titan shows it: a line per session, the one with news first.
local shown
vim.ui.select = function(items, opts) shown = vim.tbl_map(opts.format_item, items) end
titan.pick()
check(shown ~= nil and #shown == 2, ":Titan lists both: " .. vim.inspect(shown))

-- A session asks to run a command in a pane: the question shows, and a no reaches it.
if not flood then
  local asked
  titan.config.ask = function(prompt, choices, done)
    asked = prompt
    done(choices[3])
  end
  local cmd = vim.json.encode({ action = "new_split", arguments = { direction = "right", command = "npm test" } })
  C:request({ op = "send", session = keys[2], text = "mcp split titan_do " .. cmd })
  check(wait(10000, function() return asked ~= nil end), "the question is asked: " .. tostring(asked))
  check(asked:find("npm test", 1, true) ~= nil, "it names the command")
  local f2 = C.feeds[keys[2]]
  check(wait(10000, function()
    return table.concat(vim.api.nvim_buf_get_lines(f2.buf, 0, -1, false), "\n"):find("error: ", 1, true) ~= nil and #f2.queue == 0
  end), "Deny reaches the session as a failed tool call")
end

-- A session's workers and checks: its summary, a timer, and x to stop it;
-- worker_notify shows as a notice.
if not flood then
  local function call(label, tool, input)
    C:request({ op = "queue", session = keys[2], text = ("mcp %s %s %s"):format(label, tool, vim.json.encode(input)) })
  end
  local noticed
  local notify = vim.notify
  vim.notify = function(msg, ...) if msg:find("deploy", 1, true) then noticed = msg end return notify(msg, ...) end
  call("led", "worker_ledger", { text = "Done: the cart." })
  call("sch", "worker_schedule", { task = "check CI", every_minutes = 30 })
  call("say", "worker_notify", { text = "The deploy is green" })
  check(wait(15000, function() return noticed ~= nil end), "worker_notify shows as a notice: " .. tostring(noticed))
  vim.notify = notify
  titan.open(keys[2])
  vim.cmd("Titan workers")
  local wbuf = vim.fn.bufnr("titan://workers")
  local function wtext() return table.concat(vim.api.nvim_buf_get_lines(wbuf, 0, -1, false), "\n") end
  check(wait(5000, function() return wtext():find("Done: the cart.", 1, true) and wtext():find("check CI", 1, true) end), ":Titan workers shows the summary and the timer: " .. wtext())
  for n, l in ipairs(vim.api.nvim_buf_get_lines(wbuf, 0, -1, false)) do
    if l:find("check CI", 1, true) then vim.api.nvim_win_set_cursor(0, { n, 0 }) end
  end
  vim.api.nvim_feedkeys("x", "x", false)
  check(wait(5000, function() return wtext():find("check CI", 1, true) == nil end), "x stops the check: " .. wtext())
  vim.cmd("close")
  titan.open(keys[2])

  -- :Titan mcp: the servers Claude reported, how each connected, and the
  -- tools of one opened with <CR>.
  vim.cmd("Titan mcp")
  local mbuf = vim.fn.bufnr("titan://mcp")
  local function mtext() return table.concat(vim.api.nvim_buf_get_lines(mbuf, 0, -1, false), "\n") end
  check(wait(5000, function()
    local t = mtext()
    return t:find("✓ titan", 1, true) and t:find("2 tools", 1, true) and t:find("⚑ claude.ai Gmail", 1, true)
      and t:find("needs sign-in", 1, true) and t:find("✗ broken", 1, true)
  end), ":Titan mcp lists the servers and how they connected: " .. mtext())
  for n, l in ipairs(vim.api.nvim_buf_get_lines(mbuf, 0, -1, false)) do
    if l:find("✓ titan", 1, true) then vim.api.nvim_win_set_cursor(0, { n, 0 }) end
  end
  vim.api.nvim_feedkeys(vim.keycode("<CR>"), "x", false)
  check(wait(2000, function() return mtext():find("      titan_do", 1, true) and mtext():find("      worker_start", 1, true) end), "<CR> shows a server's tools: " .. mtext())
  vim.cmd("close")
  titan.open(keys[2])

  -- /workflows in the prompt: Claude Code's own screen for it can't open
  -- here, so :Titan workflows shows the runs Claude Code keeps beside the
  -- conversation, as they go; <CR> on an agent, its conversation.
  local slug = vim.fn.resolve(project):gsub("[^%w-]", "-")
  local conv = vim.env.CLAUDE_CONFIG_DIR .. "/projects/" .. slug .. "/fake-session"
  local steps = conv .. "/subagents/workflows/wf_check-1"
  vim.fn.mkdir(steps, "p")
  vim.fn.mkdir(conv .. "/workflows/scripts", "p")
  if vim.fn.filereadable(conv .. ".jsonl") == 0 then vim.fn.writefile({}, conv .. ".jsonl") end
  vim.fn.writefile({ "export const meta = { name: 'code-change', phases: [{ title: 'Plan' }, { title: 'Build' }] }" }, conv .. "/workflows/scripts/code-change-wf_check-1.js")
  local journal = {
    vim.json.encode({ type = "started", agentId = "a1", label = "plan (fable)", phase = "Plan" }),
    vim.json.encode({ type = "result", agentId = "a1", result = { summary = "Two steps, no edits." } }),
    vim.json.encode({ type = "started", agentId = "a2", label = "build (opus)", phase = "Build" }),
  }
  vim.fn.writefile(journal, steps .. "/journal.jsonl")
  local said = function(role, content) return vim.json.encode({ type = role, isSidechain = true, message = { role = role, content = content } }) end
  vim.fn.writefile({ said("user", "Plan this change."), said("assistant", { { type = "text", text = "The plan: two steps." } }) }, steps .. "/agent-a1.jsonl")
  vim.fn.writefile({ said("assistant", { { type = "tool_use", id = "t1", name = "Bash", input = { command = "cargo test" } } }) }, steps .. "/agent-a2.jsonl")
  local pfeed = C.feeds[keys[2]]
  vim.api.nvim_set_current_win(vim.fn.win_findbuf(pfeed.prompt)[1])
  vim.api.nvim_buf_set_lines(pfeed.prompt, 0, -1, false, { "/workflows" })
  vim.api.nvim_feedkeys(vim.keycode("<C-s>"), "x", false)
  local wfbuf = vim.fn.bufnr("titan://workflows")
  local function wftext() return wfbuf > 0 and table.concat(vim.api.nvim_buf_get_lines(wfbuf, 0, -1, false), "\n") or "" end
  check(wait(5000, function()
    wfbuf = vim.fn.bufnr("titan://workflows")
    local t = wftext()
    return t:find("code-change · running · Build", 1, true) and t:find("Plan → [Build]", 1, true)
      and t:find("✓ plan (fable) · Plan  —  Two steps, no edits.", 1, true) and t:find("… build (opus) · Build  —  Bash: cargo test", 1, true)
  end), "/workflows in the prompt opens :Titan workflows, the run as it goes: " .. wftext())
  check(vim.api.nvim_buf_get_lines(pfeed.prompt, 0, -1, false)[1] == "", "and isn't sent to Claude")
  -- The run goes on: the list follows without being asked.
  table.insert(journal, vim.json.encode({ type = "result", agentId = "a2", result = { summary = "Built and tested." } }))
  vim.fn.writefile(journal, steps .. "/journal.jsonl")
  check(wait(5000, function() return wftext():find("✓ build (opus) · Build  —  Built and tested.", 1, true) end), "and follows it as it goes: " .. wftext())
  for n, l in ipairs(vim.api.nvim_buf_get_lines(wfbuf, 0, -1, false)) do
    if l:find("plan (fable)", 1, true) then vim.api.nvim_win_set_cursor(0, { n, 0 }) end
  end
  vim.api.nvim_feedkeys(vim.keycode("<CR>"), "x", false)
  local abuf = vim.fn.bufnr("titan://workflow-agent")
  local function atext() return abuf > 0 and table.concat(vim.api.nvim_buf_get_lines(abuf, 0, -1, false), "\n") or "" end
  check(wait(5000, function()
    abuf = vim.fn.bufnr("titan://workflow-agent")
    return atext():find("User: Plan this change.", 1, true) and atext():find("Claude: The plan: two steps.", 1, true)
  end), "<CR> on an agent shows its conversation: " .. atext())
  vim.cmd("close")
  vim.api.nvim_set_current_win(vim.fn.win_findbuf(wfbuf)[1])
  vim.cmd("close")
  titan.open(keys[2])
end

-- A Space: made from :Titan space's three questions, its session's feed
-- opened, then where the work stands in a buffer of its own.
if not flood then
  local answers = { "Dark mode", "add a dark theme", project }
  vim.ui.input = function(_, done) done(table.remove(answers, 1)) end
  vim.o.textwidth = 80 -- as in a config that hard-wraps text elsewhere
  titan.new_space()
  check(wait(10000, function() return #C.spaces == 1 and C.spaces[1].agent ~= nil end), ":Titan space makes a Space with its session")
  local agent = C.spaces[1].agent
  local space_id = C.spaces[1].id
  check(wait(3000, function() return C.feeds[agent] ~= nil end), "its session's feed opens")
  -- In a tab page of the Space's own, in its worktree; the tab from before
  -- keeps its folder.
  local first_tab = vim.api.nvim_list_tabpages()[1]
  check(#vim.api.nvim_list_tabpages() == 2 and vim.t.titan_space == space_id, "in a tab page of its own, marked with the Space: " .. tostring(vim.t.titan_space))
  check(vim.fn.getcwd(-1, 0):find("project.worktrees/space-dark-mode", 1, true) ~= nil, "the tab is in the Space's worktree: " .. vim.fn.getcwd(-1, 0))
  local first_cwd = vim.fn.getcwd(-1, vim.api.nvim_tabpage_get_number(first_tab))
  check(not first_cwd:find("space-dark-mode", 1, true), "the tab from before keeps its folder: " .. first_cwd)
  check(wait(3000, function() return titan.tabline_spaces():find("1", 1, true) and titan.tabline_spaces():find("Dark mode", 1, true) end),
    "the strip shows it, by number and name: " .. titan.tabline_spaces())
  check(C.spaces[1].checkout:find("project.worktrees/space-dark-mode", 1, true) ~= nil, "in a worktree of its own: " .. tostring(C.spaces[1].checkout))
  local first = table.concat(vim.api.nvim_buf_get_lines(C.feeds[agent].buf, 0, -1, false), "\n")
  check(wait(5000, function()
    first = table.concat(vim.api.nvim_buf_get_lines(C.feeds[agent].buf, 0, -1, false), "\n")
    return first:find("Space \"Dark mode\"", 1, true) ~= nil
  end), "briefed with its name and goal: " .. first:sub(1, 200))
  -- The feed moves into the worktree as it opens, so the statusline's
  -- branch is the Space's, not the project's: only the feed and its
  -- prompt with :bcd (Neovim 0.13), the whole tab before.
  local bcd = vim.fn.exists(":bcd") == 2
  local tab_dir = bcd and vim.fn.getcwd(-1, -1, C.feeds[agent].buf) or vim.fn.getcwd(-1, 0)
  check(tab_dir:find("project.worktrees/space-dark-mode", 1, true) ~= nil, "the feed moves into the Space's worktree: " .. tab_dir)
  if bcd then
    local prompt_dir = vim.fn.getcwd(-1, -1, C.feeds[agent].prompt)
    check(prompt_dir == tab_dir, "and its prompt: " .. prompt_dir)
    check(vim.fn.getcwd(-1, vim.api.nvim_tabpage_get_number(first_tab)) ~= tab_dir, "the tab from before keeps its own folder")
  end
  local branch = vim.trim(vim.fn.system({ "git", "-C", tab_dir, "branch", "--show-current" }))
  check(branch == "space/dark-mode", "where git's branch is the Space's: " .. branch)
  -- A long prompt wraps on screen, not with line breaks at 'textwidth'.
  local prompt = C.feeds[agent].prompt
  check(vim.bo[prompt].textwidth == 0 and not vim.bo[prompt].formatoptions:find("[ta]"), "the prompt never hard-wraps: fo=" .. vim.bo[prompt].formatoptions)
  vim.ui.select = function(items, opts) shown = vim.tbl_map(opts.format_item, items) end
  titan.spaces()
  check(shown and #shown == 1 and shown[1]:find("Dark mode", 1, true) ~= nil, ":Titan spaces lists it: " .. vim.inspect(shown))
  -- Some work in its checkout: one change committed, one not.
  vim.fn.writefile({ "dark: true" }, tab_dir .. "/theme.yaml")
  vim.fn.system({ "git", "-C", tab_dir, "add", "theme.yaml" })
  vim.fn.system({ "git", "-C", tab_dir, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "A dark theme" })
  vim.fn.writefile({ "x" }, tab_dir .. "/notes.txt")
  titan.open(agent)
  titan.board()
  local board = vim.fn.bufnr("titan://board/Dark mode")
  local function text() return table.concat(vim.api.nvim_buf_get_lines(board, 0, -1, false), "\n") end
  check(wait(10000, function() return board ~= -1 and text():find("## Changed since it started", 1, true) ~= nil end), ":Titan board shows where the work stands: " .. text())
  check(text():find("add a dark theme", 1, true) and text():find("A dark theme", 1, true) and text():find("?? notes.txt", 1, true) and text():find("theme.yaml", 1, true),
    "its goal, the commit on its branch, what isn't committed, and the change")
  io.stdout:write(text() .. "\n")
  -- :Titan space delete: asks whether its worktree goes too; kept, the
  -- Space is out of the list while its worktree and session stay.
  local asked
  titan.config.ask = function(_, choices, done) asked = choices; done(choices[1]) end
  vim.ui.select = function(items, _, done) done(items[1]) end
  vim.cmd("Titan space delete")
  check(wait(5000, function() return #C.spaces == 0 end), ":Titan space delete takes the Space out of the list")
  check(asked and #asked == 3 and asked[2].label:find("worktree", 1, true) ~= nil, "asking whether its worktree goes too: " .. vim.inspect(asked))
  check(vim.fn.isdirectory(tab_dir) == 1, "its worktree kept")
  check(vim.iter(C.sessions):any(function(s) return s.key == agent end), "and its session")
  check(wait(5000, function() return #vim.api.nvim_list_tabpages() == 1 end), "and the Space's tab page goes")
  -- Another, deleted with its worktree: its feed goes too.
  answers = { "Light mode", "add a light theme", project }
  titan.new_space()
  check(wait(10000, function() return #C.spaces == 1 and C.spaces[1].agent and C.feeds[C.spaces[1].agent] ~= nil end), "a second Space")
  local light = C.spaces[1]
  check(#vim.api.nvim_list_tabpages() == 2 and vim.fn.isdirectory(light.checkout) == 1, "in its own tab page and worktree")
  titan.config.ask = function(_, choices, done) done(choices[2]) end
  vim.cmd("Titan space delete")
  check(wait(5000, function() return #vim.api.nvim_list_tabpages() == 1 end), "deleted with its worktree: its tab page goes")
  check(vim.fn.isdirectory(light.checkout) == 0 and C.feeds[light.agent] == nil, "and its worktree and feed")
  check(wait(5000, function() return not vim.iter(C.sessions):any(function(s) return s.key == light.agent end) end), "and its session")
end

-- :Titan restart: titand ends and is started again, the sessions and the
-- feed in view come back, and a message sent after is answered.
if not flood then
  local pidfile = vim.fs.dirname(arg[4]) .. "/titand.pid"
  local function pid() return vim.trim(table.concat(vim.fn.readfile(pidfile), "")) end
  local was, count = pid(), #C.sessions
  titan.config.cmd = { arg[4] }
  titan.open(keys[1])
  notices = {}
  vim.cmd("Titan restart")
  local function noticed(what)
    for _, n in ipairs(notices) do if n:find(what, 1, true) then return true end end
    return false
  end
  check(wait(20000, function() return noticed("titand restarted") end), ":Titan restart ends titand and comes back to a new one: " .. vim.inspect(notices))
  check(pid() ~= was, "a new titand: " .. was .. " then " .. pid())
  check(not noticed("lost titand") and not noticed("doesn't answer"), "without a word of losing it: " .. vim.inspect(notices))
  check(wait(5000, function() return #C.sessions == count end), "its sessions are back: " .. #C.sessions .. " of " .. count)
  local f1 = C.feeds[keys[1]]
  C:request({ op = "send", session = keys[1], text = "after the restart" })
  check(wait(15000, function()
    return table.concat(vim.api.nvim_buf_get_lines(f1.buf, 0, -1, false), "\n"):find("reply to after the restart", 1, true) ~= nil
  end), "the feed open before it carries on")
end

-- After :restart (or any session file), the windows that held a feed and its
-- prompt come back as empty buffers named titan://…: the plugin puts the
-- session back in them. A new Neovim knows no feeds, so this one forgets its.
if not flood then
  vim.cmd("tabonly | only")
  titan.open(keys[1])
  local layout = #vim.api.nvim_tabpage_list_wins(0)
  local session = vim.fn.tempname() .. ".vim"
  vim.o.sessionoptions = "blank,buffers,curdir,folds,help,tabpages,winsize,terminal"
  -- Saved at another size, with numbers on: it comes back as Titan's.
  local pw = vim.fn.win_findbuf(C.feeds[keys[1]].prompt)[1]
  vim.api.nvim_win_set_height(pw, 15)
  vim.wo[pw].number = true
  vim.cmd("mksession! " .. vim.fn.fnameescape(session))
  local old = C.feeds[keys[1]]
  C.feeds[keys[1]] = nil
  vim.cmd("enew | only")
  pcall(vim.api.nvim_buf_delete, old.buf, { force = true })
  pcall(vim.api.nvim_buf_delete, old.prompt, { force = true })
  -- As after :restart: the feed comes back before titand has said which
  -- sessions there are, and so where each works.
  local known = C.sessions
  C.sessions = {}
  vim.cmd("source " .. vim.fn.fnameescape(session))
  local function restored()
    local f = C.feeds[keys[1]]
    return f and #vim.fn.win_findbuf(f.buf) == 1 and #vim.fn.win_findbuf(f.prompt) == 1
  end
  local function wins_now()
    return vim.inspect(vim.tbl_map(function(w) return vim.api.nvim_buf_get_name(vim.api.nvim_win_get_buf(w)) end, vim.api.nvim_tabpage_list_wins(0)))
  end
  check(wait(5000, restored), "after a session is restored, the feed and its prompt are back in their windows: " .. wins_now())
  check(#vim.api.nvim_tabpage_list_wins(0) == layout, "and nothing else: " .. #vim.api.nvim_tabpage_list_wins(0) .. " windows of " .. layout)
  local leftover = vim.tbl_filter(function(b) return vim.api.nvim_buf_get_name(b):find("^titan%-restored://") ~= nil end, vim.api.nvim_list_bufs())
  check(#leftover == 0, "and the empty stand-ins are gone: " .. #leftover)
  local pwin = vim.fn.win_findbuf(C.feeds[keys[1]].prompt)[1]
  check(vim.api.nvim_win_get_height(pwin) == 6 and not vim.wo[pwin].number, "and the prompt is its own height again, without numbers: " .. vim.api.nvim_win_get_height(pwin))
  local f1 = C.feeds[keys[1]]
  if vim.fn.exists(":bcd") == 2 then
    -- Once titand's list comes, the feed has its session's folder.
    C:request({ op = "list" })
    check(wait(5000, function() return vim.fn.haslocaldir(-1, -1, f1.buf) == 1 and vim.fn.haslocaldir(-1, -1, f1.prompt) == 1 end),
      "a feed brought back before titand answered gets its session's folder when it does: " .. vim.fn.getcwd(-1, -1, f1.buf))
  end
  if #C.sessions == 0 then
    C.sessions = known
  end
  check(wait(5000, function()
    return table.concat(vim.api.nvim_buf_get_lines(f1.buf, 0, -1, false), "\n"):find("reply to after the restart", 1, true) ~= nil
  end), "with the conversation in it")
  feed = C.feeds[keys[1]]
end

-- :Titan new without a folder asks which, Neovim's to start with; Esc starts nothing.
do
  local input, asked = vim.ui.input, nil
  local count = #C.sessions
  vim.ui.input = function(opts, done) asked = opts; done(nil) end
  vim.cmd("Titan new")
  check(asked and asked.completion == "dir" and asked.default:find(vim.fn.fnamemodify(vim.fn.getcwd(), ":t"), 1, true) ~= nil, ":Titan new asks which folder, Neovim's filled in")
  vim.wait(300)
  check(#C.sessions == count, "Esc starts no session")
  vim.ui.input = function(_, done) done(project) end
  vim.cmd("Titan new")
  check(wait(3000, function() return #C.sessions == count + 1 end), "a folder given starts one")
  local s = C.sessions[#C.sessions]
  check(vim.fn.fnamemodify(s.cwd or "", ":p") == vim.fn.fnamemodify(project, ":p"), "in that folder: " .. tostring(s.cwd))
  vim.ui.input = input
  C:request({ op = "end", session = s.key })
  if C.feeds[s.key] then C.feeds[s.key]:close(); C.feeds[s.key] = nil end
  check(wait(3000, function() return #C.sessions == count end), "ended again")
  titan.open(keys[1])
  feed = C.feeds[keys[1]]
end

-- The prompt keeps its height when the terminal is resized and when a split opens and closes.
do
  vim.cmd("tabnew")
  titan.open(keys[1])
  local f1 = C.feeds[keys[1]]
  local function in_tab(buf)
    for _, w in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
      if vim.api.nvim_win_get_buf(w) == buf then return w end
    end
  end
  local pwin, fwin = in_tab(f1.prompt), in_tab(f1.buf)
  local function h() return vim.api.nvim_win_get_height(pwin) end
  check(pwin and fwin, "the session in a tab of its own, with its prompt")
  local start = h()
  local lines = vim.o.lines
  vim.o.lines = lines + 20
  check(h() == start, "the prompt keeps its height when the terminal grows: " .. h())
  vim.o.lines = lines
  check(h() == start, "and shrinks: " .. h())
  vim.api.nvim_set_current_win(fwin)
  vim.cmd("split | enew")
  local extra = vim.api.nvim_get_current_win()
  check(h() == start, "when a split opens: " .. h())
  vim.cmd("wincmd =")
  check(h() == start, "and windows are evened out: " .. h())
  vim.api.nvim_win_close(extra, true)
  check(h() == start, "and the split closes: " .. h())
  if vim.fn.exists("+winpinned") == 1 then
    vim.api.nvim_set_current_win(fwin)
    vim.cmd("only")
    check(vim.api.nvim_win_is_valid(pwin), ":only in the feed keeps the prompt (pinned)")
  end
  vim.cmd("tabclose")
end

local st = flood_stats or titan.stats(feed)
io.stdout:write(vim.json.encode(st) .. "\n")
vim.cmd("qa!")
