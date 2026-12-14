-- One session's feed in a buffer, and its prompt box.
--
-- Each feed item is a block of lines whose first line an extmark holds, so
-- a block is redrawn in place when its item changes. The reply arriving is
-- a tail after the last block, added to with nvim_buf_set_text; it always
-- keeps one line, so its mark never falls off the buffer's end. Tool
-- results and thinking start folded to one line; <CR> opens or closes one.
-- Messages are drawn in batches at most every `frame_ms`.

local F = {}
F.__index = F

local uv = vim.uv
local ns = vim.api.nvim_create_namespace("titan_feed")
local Pictures = require("titan.pictures")
local Drop = require("titan.drop")
local Markdown = require("titan.markdown")
local Reader = require("titan.reader")
-- The feed's own rows' colours.
local paint_ns = vim.api.nvim_create_namespace("titan_paint")
local attach_ns = vim.api.nvim_create_namespace("titan_attach")

-- Each prompt buffer's feed, for a paste to find the feed it is for.
local by_prompt = {}

-- Files dropped on a prompt are attached, not typed: a terminal pastes a
-- drop as paths (drop.lua). F.drops = false: pasted as text.
F.drops = true
local paste = vim.paste
vim.paste = function(lines, phase)
  local feed = by_prompt[vim.api.nvim_get_current_buf()]
  if feed and F.drops and phase == -1 then
    local paths = Drop.paths(table.concat(lines, "\n"))
    if paths then
      feed:attach(paths)
      return true
    end
  end
  return paste(lines, phase)
end

local function now_ms()
  local s, us = uv.gettimeofday()
  return s * 1000 + us / 1000
end

local function split(text)
  return vim.split(text or "", "\n", { plain = true })
end

local function one_line(text)
  return ((text or ""):gsub("\n", " "))
end

-- Claude's question (AskUserQuestion): each one with its options while it
-- waits, then each with what was answered.
local function render_questions(item)
  local st = item.status or ""
  local out = { "" }
  for _, q in ipairs(item.questions) do
    local header = (q.header or "") ~= "" and (q.header .. ": ") or ""
    local line = ("  ? %s%s"):format(header, one_line(q.question))
    if st == "pending" then
      out[#out + 1] = line .. (q.multi and "   (pick any)" or "")
      for n, o in ipairs(q.options or {}) do
        local about = (o.description or "") ~= "" and ("  —  " .. one_line(o.description)) or ""
        out[#out + 1] = ("      %d. %s%s"):format(n, o.label or "", about)
      end
    else
      local answer = type(item.answers) == "table" and item.answers[q.question]
      out[#out + 1] = line .. "   " .. (answer and ("→ " .. one_line(answer)) or (st == "denied" and "not answered" or st))
    end
  end
  if st == "pending" then
    out[#out + 1] = "      a answer · d don't answer"
  end
  return out
end

-- What a permission asks to do, in Claude's own words: the command for
-- Bash, the file for an edit or a write, else the tool's input.
local function asked(item)
  if type(item.command) == "string" and item.command ~= "" then
    return item.command
  elseif type(item.path) == "string" then
    return vim.fn.fnamemodify(item.path, ":~:.")
  elseif type(item.input) == "string" and item.input ~= "" and item.input ~= "{}" then
    return item.input
  end
end

-- At most `max` lines of `text`, each indented, and how many were left out.
local function indented(text, max)
  local out, lines = {}, split(text)
  for i = 1, math.min(#lines, max) do
    out[#out + 1] = "      " .. lines[i]
  end
  if #lines > max then
    out[#out + 1] = ("      … %d more lines"):format(#lines - max)
  end
  return out
end

local function is_question(item)
  return item.kind == "permission" and type(item.questions) == "table" and #item.questions > 0
end

-- A permission to change a file, whose change can be shown before and after.
local function diffable(item)
  return item.kind == "permission" and item.path ~= nil and (item.old ~= nil or item.content ~= nil)
end

-- A tool result's pictures, each a row and the blank rows it is drawn on:
-- added to `out`, and where each one is, for drawing and gf.
local function render_pictures(item, out)
  local where = {}
  for _, path in ipairs(item.pictures or {}) do
    local w, h = Pictures.png_size(path)
    out[#out + 1] = ("      ▣ picture%s · gf opens it"):format(w and (" %d×%d"):format(w, h) or "")
    local rows = Pictures.rows_for(path)
    where[#where + 1] = { path = path, label = #out - 1, offset = #out, rows = rows }
    for _ = 1, rows do
      out[#out + 1] = ""
    end
  end
  return where
end

-- Lines for one item; `open` shows a folded item whole. Second: where its
-- pictures are, for a tool result that has some. Third: which of its lines
-- are Markdown, { from, to } (`to` not included); the others are Titan's.
local function render(item, open)
  local k = item.kind
  if k == "user" then
    local out = { "" }
    if (item.text or "") ~= "" or not item.attachments then
      for _, l in ipairs(split(item.text)) do
        out[#out + 1] = "> " .. l
      end
    end
    if type(item.attachments) == "table" and #item.attachments > 0 then
      out[#out + 1] = "> 📎 " .. table.concat(item.attachments, " · ")
    end
    return out, nil, { 0, #out }
  elseif k == "assistant" then
    local out = { "" }
    vim.list_extend(out, split(item.text))
    return out, nil, { 0, #out }
  elseif k == "thinking" then
    local lines = split(item.text)
    if not open then
      return { ("  ✻ Thinking · %d lines"):format(#lines) }
    end
    local out = { "  ✻ Thinking" }
    for _, l in ipairs(lines) do
      out[#out + 1] = "    " .. l
    end
    return out
  elseif k == "tool" then
    local what = item.description or item.summary or ""
    local line = ("  ● %s  %s"):format(item.name or "?", one_line(what))
    if item.file then
      line = line .. "  " .. item.file
    end
    return { line }
  elseif k == "tool_result" then
    local lines = split(item.text)
    local pictures = #(item.pictures or {})
    local text = vim.trim(item.text or "") ~= ""
    local head
    if item.is_error then
      head = "    ⎿ error: " .. (lines[1] or "")
    elseif pictures > 0 and not text then
      head = pictures == 1 and "    ⎿ a picture" or ("    ⎿ %d pictures"):format(pictures)
    else
      head = ("    ⎿ %d lines"):format(#lines)
    end
    local out = { head }
    local md
    if open and text then
      out[#out + 1] = "```"
      vim.list_extend(out, lines)
      out[#out + 1] = "```"
      md = { 1, #out }
    end
    -- Pictures show folded or not: they are what the result is for.
    return out, render_pictures(item, out), md
  elseif is_question(item) then
    return render_questions(item)
  elseif k == "permission" then
    local st = item.status or ""
    local what = asked(item)
    if st ~= "pending" then
      -- Answered: one line, what it was and what became of it.
      return { "", ("  ⚠ %s: %s   %s"):format(item.name or "?", one_line(what or item.text), st) }
    end
    -- Waiting: what it would do, in full, so the answer is to that.
    local out = { "", ("  ⚠ %s wants to: %s"):format(item.name or "?", one_line(item.description or item.text)) }
    if what then
      vim.list_extend(out, indented(what, 15))
    end
    out[#out + 1] = "    a allow · A always · d deny" .. (diffable(item) and " · D diff" or "")
    return out
  elseif k == "blocked" then
    local keys = item.allowed and "   allowed" or "   a allow once"
    return { ("  ⛔ %s blocked: %s%s"):format(item.name or "?", one_line(item.text), keys) }
  elseif k == "trust" then
    return { "", ("  ⚠ Claude Code hasn't been trusted in %s   a trust it"):format(item.text or "") }
  else
    return { ("  · %s"):format(one_line(item.text)) }
  end
end

function F.new(client, key, title, frame_ms)
  local self = setmetatable({
    client = client,
    key = key,
    frame_ms = frame_ms or 16,
    blocks = {},
    pic_blocks = {}, -- ids of blocks with pictures
    queue = {},
    stats = { lag = {}, apply = {}, messages = 0 },
  }, F)
  self.buf = vim.api.nvim_create_buf(true, true)
  pcall(vim.api.nvim_buf_set_name, self.buf, ("titan://%s/%s"):format(key, title or "session"))
  Markdown.setup_buf(self.buf)
  vim.bo[self.buf].bufhidden = "hide"
  vim.bo[self.buf].modifiable = false
  self.tail = vim.api.nvim_buf_set_extmark(self.buf, ns, 0, 0, { right_gravity = false })
  self.prompt = vim.api.nvim_create_buf(false, true)
  pcall(vim.api.nvim_buf_set_name, self.prompt, ("titan://%s/prompt"):format(key))
  vim.bo[self.prompt].filetype = "markdown"
  -- A prompt is one message: wrap it on screen, never with hard line breaks
  -- (markdown's ftplugin adds "t" to formatoptions, and 'textwidth' may be set).
  vim.bo[self.prompt].textwidth = 0
  vim.bo[self.prompt].wrapmargin = 0
  vim.bo[self.prompt].formatoptions = vim.bo[self.prompt].formatoptions:gsub("[ta]", "")
  vim.bo[self.prompt].bufhidden = "hide"
  vim.b[self.buf].titan_feed = key
  vim.b[self.prompt].titan_prompt = key
  by_prompt[self.prompt] = self
  self:keys()
  local group = vim.api.nvim_create_augroup("titan_jump_" .. key, { clear = true })
  vim.api.nvim_create_autocmd({ "WinScrolled", "WinResized", "CursorMoved", "BufWinEnter", "BufWinLeave", "WinClosed", "TabEnter", "VimResized" }, {
    group = group,
    callback = function()
      vim.schedule(function()
        self:jump_button()
        self:place_pictures()
      end)
    end,
  })
  vim.api.nvim_create_autocmd("BufWipeout", {
    buffer = self.buf,
    callback = function()
      if self.timer then
        self.timer:stop()
        self.timer:close()
        self.timer = nil
      end
      client:closed(key)
      by_prompt[self.prompt] = nil
      self.pic_blocks = {}
      self:place_pictures()
      if vim.api.nvim_buf_is_valid(self.prompt) then
        vim.api.nvim_buf_delete(self.prompt, { force = true })
      end
    end,
  })
  return self
end

-- Files for the next message: `paths` added to them, or nil to clear them.
-- They show above the prompt, by name.
function F:attach(paths)
  if paths == nil then
    self.attached = nil
  else
    self.attached = self.attached or {}
    for _, path in ipairs(paths) do
      if not vim.tbl_contains(self.attached, path) then
        self.attached[#self.attached + 1] = path
      end
    end
  end
  if not vim.api.nvim_buf_is_valid(self.prompt) then
    return
  end
  vim.api.nvim_buf_clear_namespace(self.prompt, attach_ns, 0, -1)
  if self.attached and #self.attached > 0 then
    local names = vim.tbl_map(function(path) return vim.fn.fnamemodify(path, ":t") end, self.attached)
    vim.api.nvim_buf_set_extmark(self.prompt, attach_ns, 0, 0, {
      virt_lines = { { { "📎 " .. table.concat(names, " · ") .. "   <M-x> removes them", "Comment" } } },
      virt_lines_above = true,
    })
    -- The line above the first shows only with the window at its top.
    for _, win in ipairs(vim.fn.win_findbuf(self.prompt)) do
      vim.api.nvim_win_call(win, function()
        vim.fn.winrestview({ topline = 1, topfill = 1 })
      end)
    end
  end
  self:winbar()
end

function F:request(op)
  op.session = self.key
  self.client:request(op)
end

function F:keys()
  local b, p = self.buf, self.prompt
  local function send(queue)
    return function()
      local text = table.concat(vim.api.nvim_buf_get_lines(p, 0, -1, false), "\n")
      local files = self.attached or {}
      if not text:match("%S") and #files == 0 then
        return
      end
      -- Claude reads nothing new while it waits on a question or a
      -- permission: go to it instead, and keep the message for after.
      local waiting, row = self:pending()
      if waiting then
        return self:to_pending(waiting, row)
      end
      vim.api.nvim_buf_set_lines(p, 0, -1, false, {})
      self:request({ op = queue and "queue" or "send", text = text, attachments = #files > 0 and files or nil })
      self:attach(nil)
      self.sent_at = uv.hrtime()
      self:winbar()
    end
  end
  vim.keymap.set({ "i", "n" }, "<C-s>", send(false), { buffer = p, desc = "Titan: send" })
  vim.keymap.set("n", "<CR>", send(false), { buffer = p, desc = "Titan: send" })
  vim.keymap.set({ "i", "n" }, "<M-CR>", send(true), { buffer = p, desc = "Titan: send after this turn" })
  vim.keymap.set({ "i", "n" }, "<M-x>", function()
    self:attach(nil)
  end, { buffer = p, desc = "Titan: drop the attached files" })
  for _, buf in ipairs({ b, p }) do
    vim.keymap.set({ "i", "n" }, "<C-c>", function()
      self:request({ op = "interrupt" })
    end, { buffer = buf, desc = "Titan: interrupt" })
    for key, op in pairs({ ["<M-a>"] = "allow", ["<M-A>"] = "allow_always", ["<M-d>"] = "deny" }) do
      vim.keymap.set({ "i", "n" }, key, function()
        self:answer_waiting(op)
      end, { buffer = buf, desc = "Titan: " .. op .. " what waits" })
    end
    vim.keymap.set({ "i", "n" }, "<M-b>", function()
      self:to_bottom()
    end, { buffer = buf, desc = "Titan: jump to the latest" })
    vim.keymap.set({ "i", "n" }, "<M-g>", function()
      local waiting, row = self:pending()
      if not waiting then
        return vim.notify("Titan: nothing waits on you")
      end
      self:to_pending(waiting, row)
    end, { buffer = buf, desc = "Titan: go to what waits" })
  end
  vim.keymap.set("n", "<CR>", function()
    self:toggle()
  end, { buffer = b, desc = "Titan: open or close" })
  vim.keymap.set("n", "a", function()
    self:answer("allow")
  end, { buffer = b, desc = "Titan: allow, or answer a question" })
  vim.keymap.set("n", "A", function()
    self:answer("allow_always")
  end, { buffer = b, desc = "Titan: allow always" })
  vim.keymap.set("n", "d", function()
    self:answer("deny")
  end, { buffer = b, desc = "Titan: deny" })
  vim.keymap.set("n", "i", function()
    self:focus_prompt()
  end, { buffer = b, desc = "Titan: write" })
  vim.keymap.set("n", "D", function()
    self:diff()
  end, { buffer = b, desc = "Titan: the change, side by side" })
  vim.keymap.set("n", "R", function()
    require("titan").read()
  end, { buffer = b, desc = "Titan: read the reply in the reader" })
  -- Completion in the prompt: @ the folder's files, / the slash commands.
  vim.bo[p].omnifunc = "v:lua.require'titan.feed'.omnifunc"
  vim.bo[p].completeopt = "menuone,noinsert,noselect,fuzzy"
  vim.keymap.set("i", "@", function()
    return "@" .. vim.api.nvim_replace_termcodes("<C-x><C-o>", true, false, true)
  end, { buffer = p, expr = true, desc = "Titan: mention a file" })
  vim.keymap.set("i", "/", function()
    local col = vim.api.nvim_win_get_cursor(0)[2]
    local slash = vim.api.nvim_replace_termcodes("/<C-x><C-o>", true, false, true)
    return (col == 0 and vim.api.nvim_win_get_cursor(0)[1] == 1) and slash or "/"
  end, { buffer = p, expr = true, desc = "Titan: a slash command" })
  vim.keymap.set("n", "gf", function()
    local b0 = self:block_at_cursor()
    local picture = self:picture_at_cursor()
    if picture then
      -- In the Mac's (or the desktop's) own viewer.
      vim.ui.open(picture)
    elseif b0 and b0.item.file then
      -- Made whole here, in the feed's folder (:bcd), before the other
      -- window's folder applies.
      local file = vim.fn.fnamemodify(b0.item.file, ":p")
      vim.cmd("wincmd p | edit " .. vim.fn.fnameescape(file))
    else
      vim.cmd("normal! gF")
    end
  end, { buffer = b, desc = "Titan: open the file" })
end

-- Drawing ------------------------------------------------------------------

-- The colour of line `i` of an item's block, one that is Titan's own.
local function row_color(item, i, line)
  local k = item.kind
  if k == "thinking" then
    return "TitanThinking"
  elseif k == "tool_result" then
    return (i == 1 and item.is_error) and "TitanError" or "TitanMuted"
  elseif k == "permission" then
    if item.status ~= "pending" then
      return "TitanMuted"
    end
    if vim.startswith(line, "  ⚠") or vim.startswith(line, "  ?") then
      return "TitanAsk"
    end
    if vim.startswith(line, "    a allow") or vim.startswith(line, "      a answer") then
      return "TitanMuted"
    end
    return nil
  elseif k == "blocked" then
    return "TitanError"
  elseif k == "trust" then
    return "TitanAsk"
  end
  return "TitanMuted"
end

-- Colours a block's own rows, those of `lines` outside `md`, from `row`.
function F:paint(row, item, lines, md)
  for i, line in ipairs(lines) do
    local inside = md and i - 1 >= md[1] and i - 1 < md[2]
    local color = line ~= "" and not inside and row_color(item, i, line)
    if color then
      vim.api.nvim_buf_set_extmark(self.buf, paint_ns, row + i - 1, 0, { end_col = #line, hl_group = color })
      if item.kind == "tool" and i == 1 and item.name then
        local at = line:find(item.name, 1, true)
        if at then
          vim.api.nvim_buf_set_extmark(self.buf, paint_ns, row, at - 1, { end_col = at - 1 + #item.name, hl_group = "TitanTool", priority = 4097 })
        end
      end
    end
  end
end

-- Tells the parser which rows are Markdown: each block's, and the reply
-- arriving. Blocks move only when one is added, redrawn or reset, so their
-- rows are looked up again only then.
function F:mark_markdown()
  if self.md_dirty or not self.md_spans then
    local spans = {}
    for id, b in pairs(self.blocks) do
      if b.md then
        local r = self:row_of(id)
        spans[#spans + 1] = { r + b.md[1], r + b.md[2] }
      end
    end
    table.sort(spans, function(x, y)
      return x[1] < y[1]
    end)
    self.md_spans, self.md_dirty = spans, false
  end
  local all = {}
  for i, span in ipairs(self.md_spans) do
    all[i] = span
  end
  all[#all + 1] = { self:tail_row(), vim.api.nvim_buf_line_count(self.buf) }
  Markdown.regions(self.buf, all)
end

function F:set_lines(a, b, lines)
  vim.bo[self.buf].modifiable = true
  vim.api.nvim_buf_set_lines(self.buf, a, b, false, lines)
  vim.bo[self.buf].modifiable = false
end

function F:row_of(id)
  return vim.api.nvim_buf_get_extmark_by_id(self.buf, ns, self.blocks[id].mark, {})[1]
end

function F:tail_row()
  return vim.api.nvim_buf_get_extmark_by_id(self.buf, ns, self.tail, {})[1]
end

function F:append(items)
  local at = self:tail_row()
  local lines, starts = {}, {}
  for _, item in ipairs(items) do
    if item.parent == nil then -- a subagent's own items aren't the conversation's
      if item.kind == "assistant" then
        self.last_reply = item.text
      end
      local r, pics, md = render(item, false)
      starts[#starts + 1] = { item = item, offset = #lines, n = #r, pics = pics, md = md, lines = r }
      vim.list_extend(lines, r)
    end
  end
  if #lines == 0 then
    return
  end
  self:set_lines(at, at, lines)
  for _, s in ipairs(starts) do
    local mark = vim.api.nvim_buf_set_extmark(self.buf, ns, at + s.offset, 0, { right_gravity = false })
    self.blocks[s.item.id] = { item = s.item, mark = mark, n = s.n, open = false, pics = s.pics, md = s.md }
    self:paint(at + s.offset, s.item, s.lines, s.md)
    if s.pics and #s.pics > 0 then
      self.pic_blocks[s.item.id] = true
    end
  end
  vim.api.nvim_buf_set_extmark(self.buf, ns, at + #lines, 0, { id = self.tail, right_gravity = false })
  self.md_dirty = true
end

function F:redraw(id)
  local b = self.blocks[id]
  local row = self:row_of(id)
  local lines, pics, md = render(b.item, b.open)
  vim.api.nvim_buf_clear_namespace(self.buf, paint_ns, row, row + b.n)
  self:set_lines(row, row + b.n, lines)
  b.n = #lines
  b.pics = pics
  b.md = md
  self.md_dirty = true
  self:paint(row, b.item, lines, md)
  self.pic_blocks[id] = (pics and #pics > 0) or nil
  vim.api.nvim_buf_set_extmark(self.buf, ns, row, 0, { id = b.mark, right_gravity = false })
end

function F:update(items)
  for _, item in ipairs(items) do
    local b = self.blocks[item.id]
    if b then
      b.item = item
      if item.kind == "assistant" and item.parent == nil then
        self.last_reply = item.text
      end
      self:redraw(item.id)
    end
  end
end

function F:reset(items)
  vim.api.nvim_buf_clear_namespace(self.buf, ns, 0, -1)
  vim.api.nvim_buf_clear_namespace(self.buf, paint_ns, 0, -1)
  self:set_lines(0, -1, { "" })
  self.blocks = {}
  self.pic_blocks = {}
  self.md_dirty = true
  self.tail = vim.api.nvim_buf_set_extmark(self.buf, ns, 0, 0, { right_gravity = false })
  self:append(items)
end

function F:stream_set(text)
  local at = self:tail_row()
  self:set_lines(at, -1, text == "" and { "" } or vim.list_extend({ "" }, split(text)))
end

-- Neovim 0.13 takes the text as one string, faster than splitting it into
-- lines first; older ones say no once, and get the lines from then on.
local takes_text = nil

function F:stream_add(text)
  local last = vim.api.nvim_buf_line_count(self.buf) - 1
  local col = #vim.api.nvim_buf_get_lines(self.buf, last, last + 1, false)[1]
  vim.bo[self.buf].modifiable = true
  if takes_text ~= false then
    takes_text = pcall(vim.api.nvim_buf_set_text, self.buf, last, col, last, col, text)
  end
  if not takes_text then
    vim.api.nvim_buf_set_text(self.buf, last, col, last, col, split(text))
  end
  vim.bo[self.buf].modifiable = false
end

local SPIN = { "⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏" }
local PROMPT_BAR = "Prompt · <C-s> send · <M-CR> after this turn · <C-c> interrupt"

-- Whether Claude is at work on this session: a turn going, or a message
-- just sent that titand hasn't said is being worked on yet.
function F:busy()
  local st = self.status or {}
  if st.needs_you then
    return false
  end
  return st.state == "working" or (self.sent_at ~= nil and (uv.hrtime() - self.sent_at) / 1e9 < 10)
end

-- Turns the spinner on while Claude works and off when it stops.
function F:tick()
  if self:busy() then
    if not self.timer then
      self.turn_start = self.turn_start or uv.hrtime()
      self.timer = uv.new_timer()
      self.timer:start(100, 100, vim.schedule_wrap(function()
        if vim.api.nvim_buf_is_valid(self.buf) then
          self:winbar()
        end
      end))
    end
  elseif self.timer then
    self.timer:stop()
    self.timer:close()
    self.timer, self.turn_start = nil, nil
  end
end

-- The bars of a session waiting on you: the warning colour as background,
-- so it shows from across the screen. Made again when the colours change
-- (a day/night switch); a colour scheme may set TitanNeedsYou itself.
local function needs_you_colour()
  local warn = vim.api.nvim_get_hl(0, { name = "DiagnosticWarn", link = false })
  local normal = vim.api.nvim_get_hl(0, { name = "Normal", link = false })
  vim.api.nvim_set_hl(0, "TitanNeedsYou", {
    default = true,
    bg = warn.fg or "Orange",
    fg = normal.bg or (vim.o.background == "dark" and "Black" or "White"),
    bold = true,
  })
end
needs_you_colour()
vim.api.nvim_create_autocmd("ColorScheme", {
  group = vim.api.nvim_create_augroup("titan_colours", { clear = true }),
  callback = needs_you_colour,
})
local NEEDS_YOU = "WinBar:TitanNeedsYou,WinBarNC:TitanNeedsYou"

-- Sets a window's bar, in the warning colour while the session waits on you.
local function set_bar(win, text, waiting)
  vim.wo[win].winbar = text
  local hl = vim.wo[win].winhighlight
  if waiting and hl ~= NEEDS_YOU then
    vim.wo[win].winhighlight = NEEDS_YOU
  elseif not waiting and hl == NEEDS_YOU then
    vim.wo[win].winhighlight = ""
  end
end

function F:winbar()
  self:tick()
  local st = self.status or {}
  local parts = { "Titan" }
  local cwd = st.cwd or self.cwd
  if type(cwd) == "string" and cwd ~= "" then
    parts[#parts + 1] = vim.fn.fnamemodify(cwd, ":~")
  end
  parts[#parts + 1] = st.title or ""
  local state = st.state or "?"
  local working
  if st.needs_you then
    state = "needs you" .. (st.why and (": " .. st.why) or "")
  elseif self.timer then
    local secs = math.floor((uv.hrtime() - self.turn_start) / 1e9)
    local frame = SPIN[math.floor(uv.hrtime() / 1e8) % #SPIN + 1]
    local what = (st.state == "working" and st.activity and st.activity ~= "") and st.activity or "working"
    working = ("%s %s… %ds"):format(frame, what, secs)
    state = working
  end
  parts[#parts + 1] = state
  if st.model then
    parts[#parts + 1] = st.model .. (st.effort and (" " .. st.effort) or "")
  end
  if st.mode and st.mode ~= "manual" then
    parts[#parts + 1] = ({ acceptEdits = "accept edits", auto = "auto", bypassPermissions = "YOLO" })[st.mode] or st.mode
  end
  if st.queued and st.queued > 0 then
    parts[#parts + 1] = st.queued .. " queued"
  end
  local text = table.concat(parts, " · "):gsub("%%", "%%%%")
  local waiting = self:pending()
  local needs_you = waiting ~= nil or st.needs_you == true
  for _, win in ipairs(vim.fn.win_findbuf(self.buf)) do
    set_bar(win, text, needs_you)
  end
  local bar = PROMPT_BAR
  if waiting and is_question(waiting.item) then
    bar = "Prompt · Claude asks you: <M-a> answer · <M-d> don't answer · <M-g> show it"
  elseif waiting then
    local what = one_line(asked(waiting.item) or waiting.item.text)
    if vim.fn.strchars(what) > 60 then
      what = vim.fn.strcharpart(what, 0, 59) .. "…"
    end
    bar = ("Prompt · %s wants: %s · <M-a> allow · <M-A> always · <M-d> deny · <M-g> show it"):format(
      waiting.item.name or "Claude", what:gsub("%%", "%%%%"))
  elseif st.needs_you then
    bar = "Prompt · Claude waits on you above"
  elseif working then
    bar = "Prompt · " .. working:gsub("%%", "%%%%") .. " · <M-CR> after this turn · <C-c> interrupt"
  end
  -- Files attached to the next message: in the bar too, which never
  -- scrolls away as the row above the prompt can.
  if self.attached and #self.attached > 0 then
    local names = vim.tbl_map(function(path) return vim.fn.fnamemodify(path, ":t") end, self.attached)
    local files = ("📎 %s (<M-x> removes)"):format(table.concat(names, " · ")):gsub("%%", "%%%%")
    bar = bar:gsub("^Prompt · ", function() return "Prompt · " .. files .. " · " end, 1)
  end
  for _, win in ipairs(vim.fn.win_findbuf(self.prompt)) do
    set_bar(win, bar, needs_you)
  end
end

function F:flush()
  self.scheduled = false
  self.last_flush = uv.hrtime()
  local q = self.queue
  if #q == 0 or not vim.api.nvim_buf_is_valid(self.buf) then
    return
  end
  self.queue = {}
  local started = uv.hrtime()
  local follow = {}
  local count = vim.api.nvim_buf_line_count(self.buf)
  for _, win in ipairs(vim.fn.win_findbuf(self.buf)) do
    follow[win] = vim.api.nvim_win_get_cursor(win)[1] >= count - 1
  end
  local oldest = math.huge
  local pending
  local function put_stream()
    if pending then
      self:stream_add(pending)
      pending = nil
    end
  end
  for _, m in ipairs(q) do
    oldest = math.min(oldest, m.t or math.huge)
    local t = m.type
    if t == "stream" then
      pending = (pending or "") .. m.text
      self.live = (self.live or "") .. m.text
    else
      put_stream()
      if t == "reset" then
        self:reset(m.items)
        -- A /clear, or the conversation loaded: the reader catches up.
        self.reader_reset = true
      elseif t == "append" then
        self:append(m.items)
      elseif t == "update" then
        self:update(m.items)
      elseif t == "stream_set" then
        self:stream_set(m.text)
        self.live = m.text
      elseif t == "status" then
        local was = self.status and self.status.title
        self.status = m.status
        if m.status and type(m.status.title) == "string" and m.status.title ~= was then
          -- Renamed: the buffer's name follows, for :ls and the statusline.
          pcall(vim.api.nvim_buf_set_name, self.buf, ("titan://%s/%s"):format(self.key, m.status.title))
        end
        if m.status and (m.status.state == "working" or m.status.needs_you) then
          self.sent_at = nil
        end
      end
    end
  end
  put_stream()
  local last = vim.api.nvim_buf_line_count(self.buf)
  for win, yes in pairs(follow) do
    if yes and vim.api.nvim_win_is_valid(win) then
      vim.api.nvim_win_set_cursor(win, { last, 0 })
    end
  end
  local st = self.stats
  st.apply[#st.apply + 1] = (uv.hrtime() - started) / 1e6
  if oldest < math.huge then
    st.lag[#st.lag + 1] = now_ms() - oldest
  end
  st.messages = st.messages + #q
  self:mark_markdown()
  -- A new reply: in the reader, when it follows this session.
  local View = require("titan.view")
  if self.reader_reset or self.last_reply ~= self.reader_seen then
    self.reader_reset = nil
    self.reader_seen = self.last_reply
    Reader.follow(self.key, self.last_reply)
    -- A reply done, or a /clear: the session's mddog pane gets it whole.
    self.live = nil
    View.refresh(self.key)
  elseif self.live then
    View.live(self.key, self.live)
  end
  self:winbar()
  self:follow_diff()
  self:jump_button()
  self:place_pictures()
end

-- Pictures ---------------------------------------------------------------------

-- Each picture of this feed wholly in view in a window of this tab, drawn
-- on its blank rows; the others hidden.
function F:place_pictures()
  local owner = "feed:" .. self.key .. ":"
  if not next(self.pic_blocks) then
    if self.had_pictures then
      self.had_pictures = false
      Pictures.show(owner, {})
    end
    return
  end
  if not Pictures.can_draw() then
    return
  end
  self.had_pictures = true
  local want = {}
  if vim.api.nvim_buf_is_valid(self.buf) then
    local tab = vim.api.nvim_get_current_tabpage()
    for _, win in ipairs(vim.fn.win_findbuf(self.buf)) do
      if vim.api.nvim_win_get_tabpage(win) == tab then
        local top, bottom = vim.fn.line("w0", win), vim.fn.line("w$", win)
        local width = vim.api.nvim_win_get_width(win)
        for id in pairs(self.pic_blocks) do
          local b = self.blocks[id]
          local row = b and self:row_of(id)
          for k, pic in ipairs(b and b.pics or {}) do
            local first = row + pic.offset + 1
            if pic.rows > 0 and first >= top and first + pic.rows - 1 <= bottom then
              local pos = vim.fn.screenpos(win, first, 1)
              if pos.row > 0 then
                want[owner .. win .. ":" .. id .. ":" .. k] = { path = pic.path, opts = Pictures.place(pic.path, pos.row, pos.col, width) }
              end
            end
          end
        end
      end
    end
  end
  Pictures.show(owner, want)
end

-- The picture under the cursor, or the block's first.
function F:picture_at_cursor()
  local b, _, row = self:block_at_cursor()
  if not b or not b.pics or #b.pics == 0 then
    return nil
  end
  local here = vim.api.nvim_win_get_cursor(0)[1] - 1 - row
  local pick = b.pics[1]
  for _, pic in ipairs(b.pics) do
    if pic.label <= here then
      pick = pic
    end
  end
  return pick.path
end

-- Jump to the latest ---------------------------------------------------------

vim.api.nvim_set_hl(0, "TitanJump", { default = true, link = "PmenuSel" })
local JUMP = " ↓ Latest · <M-b> "

-- Every window of this feed goes to its last line, which it then follows.
function F:to_bottom()
  local last = vim.api.nvim_buf_line_count(self.buf)
  for _, win in ipairs(vim.fn.win_findbuf(self.buf)) do
    vim.api.nvim_win_set_cursor(win, { last, 0 })
    vim.api.nvim_win_call(win, function()
      vim.cmd("normal! zb")
    end)
  end
  self:jump_button()
  -- Under neorex the conversation is in mddog: that pane to its end too.
  require("titan.view").to_end(self.key)
end

-- A small button at the foot of each window of this feed that doesn't show
-- its last line: <M-b>, or a click on it, jumps there. It goes once the
-- last line is in view.
function F:jump_button()
  self.jumps = self.jumps or {}
  local wanted = {}
  if vim.api.nvim_buf_is_valid(self.buf) then
    local last = vim.api.nvim_buf_line_count(self.buf)
    for _, win in ipairs(vim.fn.win_findbuf(self.buf)) do
      if vim.fn.line("w$", win) < last then
        wanted[win] = true
      end
    end
  end
  for win, float in pairs(self.jumps) do
    if not wanted[win] or not vim.api.nvim_win_is_valid(win) or not vim.api.nvim_win_is_valid(float) then
      pcall(vim.api.nvim_win_close, float, true)
      self.jumps[win] = nil
    end
  end
  for win in pairs(wanted) do
    local width = vim.fn.strdisplaywidth(JUMP)
    local config = {
      relative = "win",
      win = win,
      anchor = "SE",
      row = vim.api.nvim_win_get_height(win),
      col = math.floor((vim.api.nvim_win_get_width(win) + width) / 2),
      width = width,
      height = 1,
      style = "minimal",
      focusable = true,
      zindex = 50,
      noautocmd = true,
    }
    local float = self.jumps[win]
    if float then
      config.noautocmd = nil
      vim.api.nvim_win_set_config(float, config)
    else
      local buf = vim.api.nvim_create_buf(false, true)
      vim.api.nvim_buf_set_lines(buf, 0, -1, false, { JUMP })
      vim.bo[buf].bufhidden = "wipe"
      float = vim.api.nvim_open_win(buf, false, config)
      vim.wo[float].winhighlight = "Normal:TitanJump"
      vim.b[buf].titan_jump = true
      -- A click on it lands in it: jump, and go back where you were.
      vim.api.nvim_create_autocmd("WinEnter", {
        buffer = buf,
        callback = function()
          vim.schedule(function()
            local back = vim.fn.win_getid(vim.fn.winnr("#"))
            self:to_bottom()
            local prompt = vim.fn.win_findbuf(self.prompt)[1]
            if vim.api.nvim_win_is_valid(back) and not vim.b[vim.api.nvim_win_get_buf(back)].titan_jump then
              vim.api.nvim_set_current_win(back)
            elseif prompt then
              vim.api.nvim_set_current_win(prompt)
            end
          end)
        end,
      })
      self.jumps[win] = float
    end
  end
end

-- A line from titand for this session; drawn with the others in its frame.
function F:receive(m)
  self.queue[#self.queue + 1] = m
  if self.scheduled then
    return
  end
  self.scheduled = true
  local since = (uv.hrtime() - (self.last_flush or 0)) / 1e6
  vim.defer_fn(function()
    self:flush()
  end, math.max(0, math.floor(self.frame_ms - since)))
end

-- Acting on the feed --------------------------------------------------------

function F:block_at_cursor()
  local row = vim.api.nvim_win_get_cursor(0)[1] - 1
  local marks = vim.api.nvim_buf_get_extmarks(self.buf, ns, { row, 0 }, 0, { limit = 8 })
  for _, m in ipairs(marks) do
    for id, b in pairs(self.blocks) do
      if b.mark == m[1] then
        return b, id, m[2]
      end
    end
  end
end

function F:toggle()
  local b, id, row = self:block_at_cursor()
  if b and (b.item.kind == "tool_result" or b.item.kind == "thinking") then
    b.open = not b.open
    self:redraw(id)
    self:mark_markdown()
    vim.api.nvim_win_set_cursor(0, { row + 1, 0 })
    self:place_pictures()
  end
end

-- The newest question or permission still waiting on the person.
function F:pending()
  local best, row
  for id, b in pairs(self.blocks) do
    if b.item.kind == "permission" and b.item.status == "pending" then
      local r = self:row_of(id)
      if not row or r > row then
        best, row = b, r
      end
    end
  end
  return best, row
end

-- Takes the person to what is waiting, and for a question asks it.
function F:to_pending(b, row)
  local win = vim.fn.win_findbuf(self.buf)[1]
  if win then
    vim.cmd("stopinsert")
    vim.api.nvim_set_current_win(win)
    vim.api.nvim_win_set_cursor(win, { row + 1 + (render(b.item, false)[1] == "" and 1 or 0), 0 })
  end
  if is_question(b.item) then
    vim.notify("Titan: Claude is waiting on its question; answer it first. Your message stays in the prompt.")
    self:answer_block(b, "allow")
  elseif diffable(b.item) then
    self:diff(b)
  else
    vim.notify("Titan: Claude is waiting on a permission: a allow · A always · d deny. Your message stays in the prompt.")
  end
end

-- Answers what waits on the person, from anywhere in the feed or prompt.
function F:answer_waiting(op)
  local waiting = self:pending()
  if not waiting then
    return vim.notify("Titan: nothing waits on you")
  end
  self:answer_block(waiting, op)
end

function F:answer(op)
  local b = self:block_at_cursor()
  if b then
    self:answer_block(b, op)
  end
end

function F:answer_block(b, op)
  local k = b.item.kind
  if is_question(b.item) then
    -- a asks each question in turn and sends every answer; allowing it
    -- unanswered would leave Claude with no answer at all.
    local id = b.item.request_id
    if b.item.status ~= "pending" then
      return
    elseif op == "deny" then
      self:request({ op = "deny", request_id = id })
    elseif op == "allow" then
      require("titan.questions").ask(b.item.questions, function(answers)
        if answers then
          self:request({ op = "answer_question", request_id = id, answers = answers })
        end
      end, self.key)
    end
  elseif k == "permission" then
    self:request({ op = op, request_id = b.item.request_id })
  elseif k == "blocked" and op ~= "deny" then
    self:request({ op = "allow_blocked", item = b.item.id, once = op == "allow" })
  elseif k == "trust" and op ~= "deny" then
    self:request({ op = "trust" })
  end
end

-- What a permission request would change, before and after, side by side
-- in a tab of its own: the whole file, as it is and as it would be. While
-- the request waits, a, A and d answer it there and close the tab.
-- Shows the change; if anything fails on the way (an autocmd of the
-- person's config, say), the half-made tab goes and the error is said once,
-- so a session that waits on an edit never leaves empty tabs behind.
-- Whether the change's view is still open: its tab, or under neorex its
-- panes (one tab page there, so the two sides open as panes beside the feed).
local function diff_open(view)
  if not view then
    return false
  end
  if view.wins then
    for _, w in ipairs(view.wins) do
      if vim.api.nvim_win_is_valid(w) then
        return true
      end
    end
    return false
  end
  return vim.api.nvim_tabpage_is_valid(view.tab)
end

function F:diff(b)
  local before = {}
  for _, tab in ipairs(vim.api.nvim_list_tabpages()) do
    before[tab] = true
  end
  local ok, err = pcall(self.show_diff, self, b)
  if not ok then
    if self.diff_view and self.diff_view.wins then
      self:close_diff()
    end
    self.diff_view = nil
    for _, tab in ipairs(vim.api.nvim_list_tabpages()) do
      if not before[tab] and #vim.api.nvim_list_tabpages() > 1 then
        pcall(vim.cmd.tabclose, vim.api.nvim_tabpage_get_number(tab))
      end
    end
    local why = tostring(err):gsub("\nstack traceback:.*", "")
    vim.notify("Titan: couldn't show the change: " .. why, vim.log.levels.ERROR)
  end
end

function F:show_diff(b)
  b = b or self:block_at_cursor()
  local item = b and b.item
  if not item or not diffable(item) then
    return vim.notify("Titan: no change here to show")
  end
  local view = self.diff_view
  if view and view.block == b and diff_open(view) then
    if view.wins then
      for _, w in ipairs(view.wins) do
        if vim.api.nvim_win_is_valid(w) then
          return vim.api.nvim_set_current_win(w)
        end
      end
    end
    return vim.api.nvim_set_current_tabpage(view.tab)
  end
  self:close_diff()
  local before = vim.fn.filereadable(item.path) == 1 and table.concat(vim.fn.readfile(item.path, "b"), "\n") or ""
  local after
  if item.content then
    after = item.content
  else
    local at = before:find(item.old, 1, true)
    if not at then
      -- The file moved on since: show the two strings alone.
      before, after = item.old, item.new
    elseif item.replace_all then
      after = table.concat(vim.split(before, item.old, { plain = true }), item.new)
    else
      after = before:sub(1, at - 1) .. item.new .. before:sub(at + #item.old)
    end
  end
  local ft = vim.filetype.match({ filename = item.path }) or ""
  local waits = item.status == "pending"
  local keys = waits and "a allow · A always · d deny · q close" or "q close"
  local where = vim.fn.fnamemodify(item.path, ":~:."):gsub("%%", "%%%%")
  local panes = require("titan").neorex()
  if panes then
    -- neorex: each window is a Rex pane, and there is one tab page.
    vim.cmd("botright vnew")
    self.diff_view = { wins = { vim.api.nvim_get_current_win() }, block = b }
  else
    vim.cmd("tabnew")
    self.diff_view = { tab = vim.api.nvim_get_current_tabpage(), block = b }
  end
  local function side(text, name)
    local buf = vim.api.nvim_create_buf(false, true)
    vim.api.nvim_buf_set_lines(buf, 0, -1, false, vim.split(text, "\n", { plain = true }))
    pcall(vim.api.nvim_buf_set_name, buf, ("titan://%s/%s (%s)"):format(self.key, vim.fn.fnamemodify(item.path, ":t"), name))
    vim.bo[buf].filetype = ft
    vim.bo[buf].modifiable = false
    vim.bo[buf].bufhidden = "wipe"
    vim.keymap.set("n", "q", function()
      self:close_diff()
    end, { buffer = buf, nowait = true, desc = "Titan: close the change" })
    if waits then
      for key, op in pairs({ a = "allow", A = "allow_always", d = "deny" }) do
        vim.keymap.set("n", key, function()
          self:answer_block(b, op)
          self:close_diff()
          self:focus_prompt()
        end, { buffer = buf, nowait = true, desc = "Titan: " .. op .. " the change" })
      end
    end
    vim.api.nvim_win_set_buf(0, buf)
    vim.wo.winbar = ("%s · %s · %s"):format(name == "now" and "NOW" or "AFTER", where, keys)
    vim.cmd("diffthis")
  end
  side(before, "now")
  vim.cmd("rightbelow vsplit")
  if panes then
    table.insert(self.diff_view.wins, vim.api.nvim_get_current_win())
  end
  side(after, "after")
end

-- Closes the change's tab, if it is open.
function F:close_diff()
  local view = self.diff_view
  self.diff_view = nil
  if view and view.wins then
    for _, w in ipairs(view.wins) do
      if vim.api.nvim_win_is_valid(w) and #vim.api.nvim_list_wins() > 1 then
        pcall(vim.api.nvim_win_close, w, true)
      end
    end
  elseif view and vim.api.nvim_tabpage_is_valid(view.tab) and #vim.api.nvim_list_tabpages() > 1 then
    vim.cmd("tabclose " .. vim.api.nvim_tabpage_get_number(view.tab))
  end
end

-- An edit Claude asks to make opens side by side by itself, once, while
-- this feed is on screen; the tab closes when the request is answered.
function F:follow_diff()
  local view = self.diff_view
  if view and view.block.item.status ~= "pending" then
    vim.schedule(function()
      if self.diff_view == view then
        self:close_diff()
      end
    end)
  end
  if not require("titan").config.auto_diff or #vim.fn.win_findbuf(self.buf) == 0 then
    return
  end
  local waiting = self:pending()
  if not waiting or not diffable(waiting.item) then
    return
  end
  self.diffed = self.diffed or {}
  local id = waiting.item.request_id
  if self.diffed[id] then
    return
  end
  self.diffed[id] = true
  vim.schedule(function()
    if waiting.item.status == "pending" then
      vim.cmd("stopinsert")
      self:diff(waiting)
    end
  end)
end

-- Completion ---------------------------------------------------------------

-- Loads what the prompt completes, once per session shown.
function F:load_completions()
  self.client:request({ op = "files", session = self.key }, function(m)
    self.files = m.files or {}
  end)
  self.client:request({ op = "commands", session = self.key }, function(m)
    self.commands = m.commands or {}
  end)
end

-- 'omnifunc' of every prompt: @ mentions and slash commands.
function F.omnifunc(findstart, base)
  local key = vim.b.titan_prompt
  local feed = key and require("titan")._state().feeds[key]
  if findstart == 1 then
    local line = vim.api.nvim_get_current_line():sub(1, vim.api.nvim_win_get_cursor(0)[2])
    local at = line:find("@[^%s]*$")
    if at then
      return at - 1
    end
    if vim.api.nvim_win_get_cursor(0)[1] == 1 and line:match("^/%S*$") then
      return 0
    end
    return -3
  end
  if not feed then
    return {}
  end
  if base:sub(1, 1) == "@" then
    local q = base:sub(2)
    local files = feed.files or {}
    if q == "" then
      return vim.list_slice(files, 1, 200)
    end
    return vim.fn.matchfuzzy(files, q, { limit = 200 })
  end
  local out = {}
  for _, c in ipairs(feed.commands or {}) do
    local word = "/" .. c.name
    if word:find(base, 1, true) == 1 then
      out[#out + 1] = { word = word, menu = c.description, info = c.hint }
    end
  end
  return out
end

-- Windows -----------------------------------------------------------------

-- Closes this feed's windows and stops following it; the session goes on.
function F:close()
  for _, b in ipairs({ self.prompt, self.buf }) do
    if vim.api.nvim_buf_is_valid(b) then
      pcall(vim.api.nvim_buf_delete, b, { force = true })
    end
  end
end

function F:focus_prompt()
  for _, win in ipairs(vim.fn.win_findbuf(self.prompt)) do
    vim.api.nvim_set_current_win(win)
    vim.cmd("startinsert!")
    if vim.g.neorex then
      self:keep_prompt_focus(win)
    end
    return
  end
  -- Its prompt's window is gone (closed by hand, or the feed came back in a
  -- window on its own): show the feed again, which makes one.
  if vim.api.nvim_buf_is_valid(self.prompt) and vim.api.nvim_buf_is_valid(self.buf) then
    self:show()
  end
end

-- Under neorex, Rex gives focus back to the pane a palette was opened
-- from once it closes, after the prompt was focused: the feed's pane, when
-- :Titan was run there. A move to this feed within a second of focusing
-- the prompt goes back to it.
function F:keep_prompt_focus(win)
  local deadline = vim.uv.now() + 1000
  vim.api.nvim_create_autocmd("WinEnter", {
    group = vim.api.nvim_create_augroup("titan_keep_prompt", { clear = true }),
    callback = function()
      if vim.uv.now() > deadline or not vim.api.nvim_win_is_valid(win) then
        return true
      end
      if vim.api.nvim_get_current_buf() == self.buf then
        vim.schedule(function()
          if vim.api.nvim_win_is_valid(win) then
            vim.api.nvim_set_current_win(win)
            vim.cmd("startinsert!")
          end
        end)
        return true
      end
    end,
  })
end

-- The window in this tab showing a buffer marked `var` (a feed or a prompt).
local function window_with(var)
  for _, win in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
    if vim.b[vim.api.nvim_win_get_buf(win)][var] then
      return win
    end
  end
end

-- Terminals opened beside a session's feed belong to that session: they
-- hide when the tab switches to another session and come back with it.
-- parked[key] holds the hidden ones: buffer, side, and size.
local parked = {}
vim.api.nvim_create_autocmd("TermOpen", {
  group = vim.api.nvim_create_augroup("titan_terminals", { clear = true }),
  callback = function(ev)
    local win = window_with("titan_feed")
    if win then
      vim.b[ev.buf].titan_owner = vim.b[vim.api.nvim_win_get_buf(win)].titan_feed
    end
  end,
})

-- Hides this tab's terminals that belong to a session other than `key`.
local function park_others(key, keep)
  for _, w in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
    local buf = vim.api.nvim_win_get_buf(w)
    local owner = vim.b[buf].titan_owner
    if owner and owner ~= key and w ~= keep and #vim.api.nvim_tabpage_list_wins(0) > 1 then
      local vertical = vim.api.nvim_win_get_width(w) < vim.o.columns
      parked[owner] = parked[owner] or {}
      table.insert(parked[owner], {
        buf = buf,
        vertical = vertical,
        size = vertical and vim.api.nvim_win_get_width(w) or vim.api.nvim_win_get_height(w),
      })
      vim.api.nvim_win_hide(w)
    end
  end
end

-- Brings back `key`'s terminals hidden by park_others, where they were.
local function unpark(key, back)
  for _, t in ipairs(parked[key] or {}) do
    if vim.api.nvim_buf_is_valid(t.buf) and #vim.fn.win_findbuf(t.buf) == 0 then
      vim.cmd(("botright %s%dsplit"):format(t.vertical and "vertical " or "", t.size))
      vim.api.nvim_win_set_buf(0, t.buf)
    end
  end
  parked[key] = nil
  vim.api.nvim_set_current_win(back)
end

-- The prompt's window: this many lines.
local PROMPT_HEIGHT = 6

-- The prompt's height stays when Neovim evens out windows: a terminal
-- resized, a split opened or closed. :resize still changes it. Only this
-- window's: windows opened later don't take it on. On Neovim 0.13 it is
-- pinned too: :only keeps it; only closing it by name closes it.
local function fix_height(win)
  vim.api.nvim_set_option_value("winfixheight", true, { scope = "local", win = win })
  if vim.fn.exists("+winpinned") == 1 then
    vim.api.nvim_set_option_value("winpinned", true, { scope = "local", win = win })
  end
end

-- Shows the feed with its prompt under it. Switching sessions reuses the
-- feed and prompt windows already in this tab; else the feed takes the
-- current window. `opts.here`: the current window, a place made for it
-- (:tab Titan under neorex, :vert Titan), with a prompt of its own, and
-- the sessions already in view left as they are.
function F:show(opts)
  local alone = opts and opts.here
  local here = vim.api.nvim_get_current_win()
  local win = alone and here or vim.b[vim.api.nvim_win_get_buf(here)].titan_feed and here or window_with("titan_feed") or here
  if not alone and vim.b[vim.api.nvim_win_get_buf(win)].titan_prompt then
    win = window_with("titan_feed") or win
  end
  -- No feed window, only a prompt's (under neorex the feed's place is a
  -- mddog pane): the feed gets a window above it, so the prompt keeps its own.
  if not alone and vim.b[vim.api.nvim_win_get_buf(win)].titan_prompt then
    vim.api.nvim_set_current_win(win)
    vim.cmd("aboveleft split")
    win = vim.api.nvim_get_current_win()
  end
  local was = vim.api.nvim_win_get_buf(win)
  if vim.b[was].titan_owner and vim.b[was].titan_owner ~= self.key then
    -- The feed takes the window of another session's terminal: keep it for later.
    parked[vim.b[was].titan_owner] = parked[vim.b[was].titan_owner] or {}
    table.insert(parked[vim.b[was].titan_owner], { buf = was, vertical = true, size = math.floor(vim.o.columns / 2) })
  end
  if not alone then
    park_others(self.key, win)
  end
  vim.api.nvim_set_current_win(win)
  vim.api.nvim_win_set_buf(win, self.buf)
  -- Another session in view: the reader shows its latest reply.
  if Reader.current ~= self.key then
    Reader.current = self.key
    Reader.follow(self.key, self.last_reply)
  end
  vim.wo[win].wrap = true
  vim.wo[win].linebreak = true
  vim.wo[win].conceallevel = 2
  -- Titan's style keeps Markdown drawn on the cursor's row too; a plugin
  -- that draws the feed decides that itself.
  vim.wo[win].concealcursor = Markdown.plugin_draws(self.buf) and "" or "nc"
  vim.wo[win].number = false
  vim.wo[win].relativenumber = false
  vim.wo[win].signcolumn = "no"
  -- The feed takes what room there is (its window may have held a prompt).
  vim.api.nvim_set_option_value("winfixheight", false, { scope = "local", win = win })
  vim.api.nvim_win_set_cursor(win, { vim.api.nvim_buf_line_count(self.buf), 0 })
  local pwin = not alone and window_with("titan_prompt") or nil
  if pwin and pwin ~= win then
    vim.api.nvim_win_set_buf(pwin, self.prompt)
    fix_height(pwin)
  else
    vim.cmd("belowright " .. PROMPT_HEIGHT .. "split")
    pwin = vim.api.nvim_get_current_win()
    vim.api.nvim_win_set_buf(pwin, self.prompt)
    fix_height(pwin)
    vim.api.nvim_set_current_win(win)
  end
  -- A prompt window this Neovim hasn't set up (a new one, or one :restart
  -- or a session file brought back at whatever size): its height and
  -- looks. One set up before keeps the height it was given.
  if not vim.w[pwin].titan_prompt_set then
    vim.w[pwin].titan_prompt_set = true
    vim.api.nvim_win_set_height(pwin, PROMPT_HEIGHT)
    vim.wo[pwin].winbar = PROMPT_BAR
    vim.wo[pwin].number = false
    vim.wo[pwin].relativenumber = false
    vim.wo[pwin].signcolumn = "no"
  end
  unpark(self.key, win)
  self:winbar()
  self:load_completions()
  self:request({ op = "seen" })
  self:focus_prompt()
  -- Under neorex: its conversation in mddog, in the feed's place.
  require("titan.view").attach(self)
end

return F
