-- The mddog pane takes the feed's place: it opens where Rex shows the
-- feed's window, and the feed's window closes. It closes when another
-- session takes that prompt, or Neovim quits.

local Config = require("titan.config")
local Mddog = require("titan.mddog")
local Reader = require("titan.reader")
local State = require("titan.state")
local V = require("titan.view.base")

-- The mddog pane's share of the feed's place, in percent; the prompt has
-- the rest (`prompt_share`). Rex keeps it when its Autobalance Splits is off.
local function ratio()
  local share = tonumber(Config.values.prompt_share) or 0.25
  return math.floor(100 * (1 - math.min(0.9, math.max(0.1, share))) + 0.5)
end
-- Milliseconds given neorex to close the prompt's old pane before the
-- prompt's pane is focused.
V.settle = 200

-- The label of neorex's first pane (the Rex block it started in,
-- $REX_BLOCK), or nil.
local function root_label()
  for _, b in ipairs(V.blocks() or {}) do
    if b.block_id == vim.env.REX_BLOCK then
      return b.label
    end
  end
end

-- Closes the feed's windows, leaving the prompt: the mddog pane is its
-- place. The prompt moves into the feed's window, the rest of the split
-- the mddog pane was made from, and its own window closes. Not when the
-- prompt is in neorex's first pane: that window never closes, neorex
-- stops when it does; the feed's closes then. Returns the Rex block the
-- prompt is in after, when it's known.
local function hide_feed(feed, anchor)
  local swap = root_label() ~= "prompt" or (anchor ~= nil and anchor == vim.env.REX_BLOCK)
  local prompt_block = not swap and vim.env.REX_BLOCK or nil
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
      prompt_block = anchor
      swap = false
    elseif #vim.api.nvim_list_wins() > 1 then
      pcall(vim.api.nvim_win_close, w, false)
    end
  end
  -- The prompt's bar again, now that the feed's isn't on screen.
  feed:winbar()
  return prompt_block
end

-- Rex focus on the prompt's pane. When the prompt's old window closes,
-- Rex gives focus to the pane beside it, the mddog pane, and keys would go
-- to mddog; Neovim's current window doesn't change, so neorex doesn't move
-- it back. Only when the prompt is Neovim's current window, after neorex
-- has closed the old pane.
local function focus_prompt(feed, block)
  if not block then
    return
  end
  vim.defer_fn(function()
    local pw = vim.fn.win_findbuf(feed.prompt)[1]
    if pw and pw == vim.api.nvim_get_current_win() then
      V.run({ V.rex(), "focus", block })
    end
  end, V.settle)
end

-- Closes the mddog panes of sessions whose prompt isn't shown any more,
-- but for one, which is returned: the pane of the session `keep` took the
-- prompt from. Its pane gives its place to the new one (V.attach), so the
-- windows beside it (a Space's note) keep theirs.
local function close_others(keep)
  local kept
  for key, block in pairs(V.panes) do
    local feed = State.feeds[key]
    if key ~= keep and not (feed and #vim.fn.win_findbuf(feed.prompt) > 0) then
      V.panes[key] = nil
      if not kept and V.alive(block) then
        kept = block
      else
        V.run({ V.rex(), "block", "close", block })
      end
    end
  end
  return kept
end

-- After `feed` is shown: its mddog pane in its feed's place, or the one
-- already open kept, and the feed's window closed. `done()` runs once
-- that's settled.
function V.attach(feed, done)
  if not V.on() then
    return
  end
  done = done or function() end
  local key = feed.key
  local old = close_others(key)
  local function close_old()
    if old then
      V.run({ V.rex(), "block", "close", old })
      old = nil
    end
  end
  if V.panes[key] and V.alive(V.panes[key]) then
    close_old()
    return vim.schedule(function()
      if #vim.fn.win_findbuf(feed.buf) > 0 then
        focus_prompt(feed, hide_feed(feed, V.block_of(feed.buf)))
      end
      done()
    end)
  end
  V.panes[key] = nil
  V.write(key, V.base[key] or ("# " .. ((feed.status or {}).title or key) .. "\n"))
  -- neorex makes the feed's pane a moment after its window: looked for a
  -- few times.
  local tries = 0
  local function place()
    tries = tries + 1
    if #vim.fn.win_findbuf(feed.buf) == 0 then
      return close_old()
    end
    local anchor = V.block_of(feed.buf)
    -- The prompt in neorex's first pane: the mddog pane is split from it,
    -- so the prompt keeps the rest of its own pane.
    local from = anchor
    if anchor and root_label() == "prompt" and vim.env.REX_BLOCK then
      from = vim.env.REX_BLOCK
    end
    if not anchor then
      if tries < 20 then
        vim.defer_fn(place, 100)
      else
        close_old()
        done()
      end
      return
    end
    -- Another session's pane was where this one goes: split from it, and
    -- it closes after, so this one has its place whole and nothing beside
    -- it grows into it.
    if old then
      from = old
    end
    local label = "Titan · " .. ((feed.status or {}).title or V.label_of(feed.buf))
    local editor = Mddog.editor()
    local out = V.run({ V.rex(), "split", "--json", "--focus=false", "--split", "above", "--ratio", tostring(ratio()), "--label", label, "-b", from,
      "--", "/usr/bin/env", "EDITOR=" .. editor, "MDD_HANDOFF=" .. (V.handoff_cmd(key) or ""), Reader.exe(), V.file(key) })
    local ok, said = pcall(vim.json.decode, out or "")
    local block = ok and type(said) == "table" and type(said.block_ids) == "table" and said.block_ids[1] or nil
    close_old()
    if not block then
      vim.notify("Titan: couldn't open the session in mddog", vim.log.levels.WARN)
      return done()
    end
    V.panes[key] = block
    focus_prompt(feed, hide_feed(feed, anchor))
    -- A session opens on its latest reply.
    V.refresh(key, true)
    done()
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
