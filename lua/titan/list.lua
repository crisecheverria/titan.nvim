-- The sessions as titand last listed them: which need you, in what order,
-- and which one is in view. Nothing here opens or changes one.

local State = require("titan.state")

local L = {}

-- The session `key` as titand last listed it.
function L.by_key(key)
  for _, s in ipairs(State.sessions) do
    if s.key == key then
      return s
    end
  end
end

-- Who session `key` is with: "Claude", or another agent by its name.
function L.agent(key)
  return (L.by_key(key) or {}).agent or "Claude"
end

-- The sessions whose feed is in a window, as a set of keys.
function L.shown_keys()
  local shown = {}
  for key, feed in pairs(State.feeds) do
    if #vim.fn.win_findbuf(feed.buf) > 0 then
      shown[key] = true
    end
  end
  return shown
end

-- A Space's mark: worktree gone, needs you, working, error, ready or done,
-- not running.
function L.space_mark(sp)
  if sp.gone then
    return "✗"
  elseif sp.needs_you or sp.state == "blocked" then
    return "⚑"
  elseif sp.state == "working" then
    return "…"
  elseif sp.state == "error" then
    return "!"
  elseif sp.state == "idle" or sp.state == "done" then
    return "✓"
  end
  return "○"
end

-- The Space whose session `s` is, and its number in the Spaces strip.
function L.space_of(s)
  for n, sp in ipairs(State.spaces) do
    if sp.agent == s.key then
      return sp, n
    end
  end
end

-- Whether `s` was the session of a Space since deleted: named as titand
-- names a Space's session, in a worktree, and no Space has it now.
function L.old_space(s)
  return not s.space and not L.space_of(s) and type(s.title) == "string"
    and s.title:find("^Space: ") ~= nil and (s.cwd or ""):find("%.worktrees/") ~= nil
end

-- Sessions in the order they matter: waiting on you, the Spaces' by
-- number, news, the rest newest first, and last those of deleted Spaces;
-- each one's workers right under it.
function L.ranked()
  local function rank(s)
    if s.needs_you then
      return 0
    elseif L.space_of(s) then
      return 1
    elseif L.old_space(s) then
      return 4
    end
    return s.unseen and 2 or 3
  end
  local function before(a, b)
    if rank(a) ~= rank(b) then
      return rank(a) < rank(b)
    end
    local _, na = L.space_of(a)
    local _, nb = L.space_of(b)
    if na and nb then
      return na < nb
    end
    return (a.updated or 0) > (b.updated or 0)
  end
  local keys, tops, kids = {}, {}, {}
  for _, s in ipairs(State.sessions) do
    keys[s.key] = true
  end
  for _, s in ipairs(vim.deepcopy(State.sessions)) do
    if s.parent and keys[s.parent] then
      kids[s.parent] = kids[s.parent] or {}
      table.insert(kids[s.parent], s)
    else
      tops[#tops + 1] = s
    end
  end
  table.sort(tops, before)
  local list = {}
  local function add(s, depth)
    s.depth = depth
    list[#list + 1] = s
    local mine = kids[s.key] or {}
    table.sort(mine, before)
    for _, k in ipairs(mine) do
      add(k, depth + 1)
    end
  end
  for _, s in ipairs(tops) do
    add(s, 0)
  end
  return list
end

-- A session's name in the list: a Space's (or a deleted Space's) without
-- "Space: " in front, its workers indented under it.
function L.name(s)
  local sp = L.space_of(s)
  local name = sp and (sp.name or sp.id) or s.title or s.key
  if not sp and L.old_space(s) then
    name = name:gsub("^Space: ", "")
  end
  return string.rep("  ", s.depth or 0) .. ((s.depth or 0) > 0 and "↳ " or "") .. name
end

-- Where a session works: a worktree as "project · branch" (its folder's
-- name when the Space is gone), any other folder with home as ~.
function L.where(s)
  local sp = L.space_of(s)
  local cwd = s.cwd or sp and sp.checkout
  local project, dir = (cwd or ""):match("([^/]+)%.worktrees/([^/]+)/?$")
  if project then
    return project .. " · " .. (sp and sp.branch or dir)
  end
  return cwd and vim.fn.fnamemodify(cwd, ":~") or ""
end

-- A session's state: its Space's when titand hasn't said its own yet.
function L.state(s)
  local sp = L.space_of(s)
  return s.needs_you and ("needs you" .. (s.why and (": " .. s.why) or "")) or s.state or sp and sp.state or ""
end

-- How wide the list's name, state and folder columns are, to line up.
function L.widths(list)
  local w = { name = 0, state = 0, where = 0 }
  for _, s in ipairs(list) do
    w.name = math.max(w.name, vim.fn.strdisplaywidth(L.name(s)))
    w.state = math.max(w.state, vim.fn.strdisplaywidth(L.state(s)))
    w.where = math.max(w.where, vim.fn.strdisplaywidth(L.where(s)))
  end
  return w
end

local function pad(text, width)
  return text .. string.rep(" ", (width or 0) - vim.fn.strdisplaywidth(text))
end

-- A session as a line of the list: a Space's number and mark first, then
-- its name, state and folder, in columns as wide as `widths` says.
function L.label(s, widths)
  local w = widths or {}
  local sp, n = L.space_of(s)
  local mark = s.needs_you and "⚑" or s.unseen and "●" or s.state == "working" and "…" or sp and L.space_mark(sp) or " "
  local where, old = L.where(s), L.old_space(s)
  return ("%-2s%s  %s  %s  %s"):format(n or "", mark, pad(L.name(s), w.name), pad(L.state(s), w.state),
    old and (pad(where, w.where) .. "  Space deleted") or where)
end

-- The feed in view, or whose prompt is; nil when neither.
function L.current_feed()
  local buf = vim.api.nvim_get_current_buf()
  for _, feed in pairs(State.feeds) do
    if feed.buf == buf or feed.prompt == buf then
      return feed
    end
  end
end

-- How many sessions need you, have news, and are working.
function L.counts()
  local c = { need = 0, news = 0, working = 0 }
  for _, s in ipairs(State.sessions) do
    if s.needs_you then
      c.need = c.need + 1
    elseif s.unseen then
      c.news = c.news + 1
    elseif s.state == "working" then
      c.working = c.working + 1
    end
  end
  return c
end

function L.statusline()
  local c = L.counts()
  local parts = {}
  if c.need > 0 then
    parts[#parts + 1] = "⚑ " .. c.need
  end
  if c.news > 0 then
    parts[#parts + 1] = "● " .. c.news
  end
  if c.working > 0 then
    parts[#parts + 1] = "… " .. c.working
  end
  return table.concat(parts, " · ")
end

-- current_feed, or says there is none.
function L.need_feed()
  return L.current_feed() or vim.notify("Titan: no session in view") and nil
end

return L
