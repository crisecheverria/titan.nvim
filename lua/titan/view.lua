-- Under neorex, where each Neovim window is a Rex pane, a session's pane
-- shows its conversation in mddog (https://mddog.dev) instead of the feed:
-- real heading sizes, tables, diagrams and pictures. The prompt stays a
-- Neovim pane under it.
--
-- Each session has a file of its own: its whole conversation since the
-- last /clear, written again when a reply is done or the conversation is
-- cleared, and with the reply being written added at the end as it comes,
-- a few times a second at most. mddog reloads the file when it changes.
--
-- The mddog pane takes the feed's place: it opens where Rex shows the
-- feed's window (found by its label, the session's title), and the feed's
-- window closes. It closes when another session takes that prompt, or
-- Neovim quits.

local Reader = require("titan.reader")

local V = {}

-- key -> the Rex block of its mddog pane.
V.panes = {}
-- key -> the whole conversation last fetched.
V.base = {}
-- fetch(key, done(text)): the whole conversation of session `key`; set by
-- titan's init.
V.fetch = nil
-- Commands, for checks to replace: run(argv) -> output or nil, why.
V.run = Reader.run
-- Rex's own command, or nil.
V.rex = Reader.rex
-- Milliseconds between writes of a reply being written.
V.every = 250
-- The mddog pane's share of the feed's place, in percent; the prompt has
-- the rest. Rex keeps it when its Autobalance Splits is off.
V.ratio = 85

-- Whether a session's pane shows mddog here: under neorex, with its
-- settings on, mddog and Rex there.
function V.on()
  local ok, titan = pcall(require, "titan")
  return vim.g.neorex == true and ok and titan.neorex() and Reader.exe() ~= nil
    and vim.env.REX_BLOCK ~= nil and V.rex() ~= nil or false
end

local function dir()
  local d = vim.fn.stdpath("cache") .. "/titan/read"
  vim.fn.mkdir(d, "p")
  return d
end

function V.file(key)
  return dir() .. "/" .. key .. ".md"
end

-- Whether mddog in `block` shows the end of its file: its bar says 100%.
local function at_end(block)
  local out = V.run({ V.rex(), "capture", "-b", block })
  local last = out and out:match("([^\n]*)%s*$") or ""
  local pct = tonumber(last:match("(%d+)%%%s*$"))
  return pct == nil or pct >= 100
end

-- key -> the conversation as last written, and the questions Claude has
-- open, shown in full after it (Rex's palette cuts long lines).
local shown, asking = {}, {}

-- `text` in the session's file, with the open questions after it. mddog
-- reloads it where it was: when it showed the end (or `to_end`), it is
-- sent G to show the new end too.
local function write(key, text, to_end)
  shown[key] = text
  if asking[key] then
    text = text:gsub("%s+$", "") .. "\n\n" .. asking[key]
  end
  local block = V.panes[key]
  local follow = block and (to_end or at_end(block))
  local f = io.open(V.file(key), "w")
  if f then
    f:write(Reader.local_images(text))
    f:close()
  end
  if follow then
    vim.defer_fn(function()
      if V.panes[key] == block then
        V.run({ V.rex(), "send", "-b", block, "G" })
      end
    end, 300)
  end
end

-- The conversation `base` with the reply being written, `text`, after it.
function V.with_live(base, text)
  base = base:gsub("%s+$", "")
  return base .. (base == "" and "" or "\n\n") .. "## Claude\n\n" .. text
end

-- key -> the reply being written and the timer that writes it.
local timers = {}

-- The whole conversation fetched again and written; a reply still waiting
-- to be written is dropped, the whole one has it.
function V.refresh(key)
  if not V.panes[key] or not V.fetch then
    return
  end
  if timers[key] then
    timers[key].text = nil
  end
  V.fetch(key, function(text)
    if type(text) == "string" then
      V.base[key] = text
      local t = timers[key]
      write(key, (t and t.text) and V.with_live(text, t.text) or text)
    end
  end)
end

-- The reply being written, `text`, after the conversation so far; written
-- at most every V.every ms.
function V.live(key, text)
  if not V.panes[key] or type(text) ~= "string" or text == "" then
    return
  end
  timers[key] = timers[key] or {}
  local t = timers[key]
  t.text = text
  if t.timer then
    return
  end
  t.timer = vim.defer_fn(function()
    t.timer = nil
    if V.panes[key] and t.text then
      write(key, V.with_live(V.base[key] or "", t.text))
    end
  end, V.every)
end

-- Shows `md`, Claude's open questions in full, at the end of the session's
-- pane until they're answered (`md` nil takes them away).
function V.question(key, md)
  if not V.panes[key] then
    return
  end
  asking[key] = md
  write(key, shown[key] or V.base[key] or "", md ~= nil)
end

-- What `rex block ls` says, or nil.
local function blocks()
  local out = V.rex() and V.run({ V.rex(), "block", "ls", "--json", "--short=false" })
  local ok, said = pcall(vim.json.decode, out or "")
  return ok and type(said) == "table" and type(said.blocks) == "table" and said.blocks or nil
end

local function alive(block)
  for _, b in ipairs(blocks() or {}) do
    if b.block_id == block then
      return true
    end
  end
  return false
end

-- The Rex block showing the feed's window: labelled as neorex labels it,
-- the tail of its buffer's name, in the Rex window of this Neovim's pane.
local function feed_block(feed)
  local said = blocks()
  if not said then
    return nil
  end
  local label = vim.api.nvim_buf_get_name(feed.buf):match("^titan://[^/]+/(.*)$")
  local window
  for _, b in ipairs(said) do
    if b.block_id == vim.env.REX_BLOCK then
      window = b.window_id
    end
  end
  for _, b in ipairs(said) do
    if b.label == label and (window == nil or b.window_id == window) then
      return b.block_id
    end
  end
end

-- The label of neorex's first pane (the Rex block it started in,
-- $REX_BLOCK), or nil.
local function root_label()
  for _, b in ipairs(blocks() or {}) do
    if b.block_id == vim.env.REX_BLOCK then
      return b.label
    end
  end
end

-- Closes the feed's windows, leaving the prompt: the mddog pane is its
-- place. The prompt moves into the feed's window, the rest of the split
-- the mddog pane was made from, and its own window closes. Not when the
-- prompt is in neorex's first pane: that window never closes, neorex
-- stops when it does; the feed's closes then.
local function hide_feed(feed, anchor)
  local swap = root_label() ~= "prompt" or (anchor ~= nil and anchor == vim.env.REX_BLOCK)
  local was = vim.api.nvim_get_current_win()
  for _, w in ipairs(vim.fn.win_findbuf(feed.buf)) do
    if swap then
      local pw = vim.fn.win_findbuf(feed.prompt)[1]
      local bar = pw and vim.wo[pw].winbar or ""
      vim.api.nvim_win_set_buf(w, feed.prompt)
      vim.wo[w].winbar = bar
      vim.wo[w].number = false
      vim.wo[w].relativenumber = false
      vim.wo[w].signcolumn = "no"
      vim.w[w].titan_prompt_set = true
      if pw and pw ~= w then
        pcall(vim.api.nvim_win_close, pw, false)
      end
      if pw == was then
        vim.api.nvim_set_current_win(w)
        vim.cmd("startinsert!")
      end
      swap = false
    elseif #vim.api.nvim_list_wins() > 1 then
      pcall(vim.api.nvim_win_close, w, false)
    end
  end
end

-- Closes the mddog panes of sessions whose prompt isn't shown any more.
local function close_others(keep)
  local titan = require("titan")
  for key, block in pairs(V.panes) do
    local feed = titan._state().feeds[key]
    if key ~= keep and not (feed and #vim.fn.win_findbuf(feed.prompt) > 0) then
      V.run({ V.rex(), "block", "close", block })
      V.panes[key] = nil
    end
  end
end

-- After `feed` is shown: its mddog pane in its feed's place, or the one
-- already open kept, and the feed's window closed.
function V.attach(feed)
  if not V.on() then
    return
  end
  local key = feed.key
  close_others(key)
  if V.panes[key] and alive(V.panes[key]) then
    return vim.schedule(function()
      if #vim.fn.win_findbuf(feed.buf) > 0 then
        hide_feed(feed, feed_block(feed))
      end
    end)
  end
  V.panes[key] = nil
  write(key, V.base[key] or ("# " .. ((feed.status or {}).title or key) .. "\n"))
  -- neorex makes the feed's pane a moment after its window: looked for a
  -- few times.
  local tries = 0
  local function place()
    tries = tries + 1
    if #vim.fn.win_findbuf(feed.buf) == 0 then
      return
    end
    local anchor = feed_block(feed)
    -- The prompt in neorex's first pane: the mddog pane is split from it,
    -- so the prompt keeps the rest of its own pane.
    local from = anchor
    if anchor and root_label() == "prompt" and vim.env.REX_BLOCK then
      from = vim.env.REX_BLOCK
    end
    if not anchor then
      if tries < 20 then
        vim.defer_fn(place, 100)
      end
      return
    end
    local name = vim.api.nvim_buf_get_name(feed.buf):match("^titan://[^/]+/(.*)$")
    local label = "Titan · " .. ((feed.status or {}).title or name or key)
    local editor = (vim.env.EDITOR and vim.env.EDITOR ~= "") and vim.env.EDITOR or vim.v.progpath
    local out = V.run({ V.rex(), "split", "--json", "--focus=false", "--split", "above", "--ratio", tostring(V.ratio), "--label", label, "-b", from,
      "--", "/usr/bin/env", "EDITOR=" .. editor, Reader.exe(), V.file(key) })
    local ok, said = pcall(vim.json.decode, out or "")
    local block = ok and type(said) == "table" and type(said.block_ids) == "table" and said.block_ids[1] or nil
    if not block then
      return vim.notify("Titan: couldn't open the session in mddog", vim.log.levels.WARN)
    end
    V.panes[key] = block
    hide_feed(feed, anchor)
    V.refresh(key)
  end
  vim.schedule(place)
end

-- Every mddog pane closes when Neovim quits.
function V.close_all()
  for key, block in pairs(V.panes) do
    V.run({ V.rex(), "block", "close", block })
    V.panes[key] = nil
  end
end

vim.api.nvim_create_autocmd("VimLeavePre", {
  group = vim.api.nvim_create_augroup("titan_view", { clear = true }),
  callback = function()
    pcall(V.close_all)
  end,
})

return V
