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

-- Sessions in the order they matter: waiting on you, news, then newest;
-- each one's workers right under it.
function L.ranked()
  local function rank(s)
    return s.needs_you and 0 or s.unseen and 1 or 2
  end
  local function before(a, b)
    if rank(a) ~= rank(b) then
      return rank(a) < rank(b)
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

-- A session as a line of the list.
function L.label(s)
  local mark = s.needs_you and "⚑" or s.unseen and "●" or s.state == "working" and "…" or " "
  local where = s.cwd and vim.fn.fnamemodify(s.cwd, ":~") or ""
  local state = s.needs_you and ("needs you" .. (s.why and (": " .. s.why) or "")) or s.state
  local indent = string.rep("  ", s.depth or 0) .. ((s.depth or 0) > 0 and "↳ " or "")
  return ("%s %s%s  ·  %s  ·  %s"):format(mark, indent, s.title or s.key, state, where)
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
