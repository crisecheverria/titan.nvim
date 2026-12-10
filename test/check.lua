-- Headless check of titan.nvim against a running titand on the fake Claude.
-- nvim --headless -u NONE -l check.lua PLUGIN_DIR PROJECT [flood]
vim.opt.rtp:prepend(arg[1])
local project, flood = arg[2], arg[3] == "flood"
local titan = require("titan")
titan.setup({ cmd = false, notify = true })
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
  vim.paste({ "look at these" }, -1)
  check(table.concat(vim.api.nvim_buf_get_lines(feed.prompt, 0, -1, false)):find("look at these", 1, true) ~= nil, "an ordinary paste is still text")
  vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<M-x>", true, false, true), "x", false)
  check(feed.attached == nil and above() == "", "<M-x> removes them")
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
  check(wait(3000, function() return C.feeds[agent] ~= nil end), "its session's feed opens")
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
    check(vim.fn.getcwd(-1, 0) ~= tab_dir, "the tab keeps its own folder: " .. vim.fn.getcwd(-1, 0))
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

local st = titan.stats(feed)
io.stdout:write(vim.json.encode(st) .. "\n")
vim.cmd("qa!")
