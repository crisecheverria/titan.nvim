-- A tab page for each Space, in its worktree: made the first time the
-- Space opens, gone back to after. And going from one Space to another:
-- by number, the next, the one before, the last one you were in.
--
-- Not under neorex (one tab page there) or with space_tabs = false: the
-- Space's session opens where you are, as any session does.

local Client = require("titan.client")
local Config = require("titan.config")
local Sessions = require("titan.sessions")
local State = require("titan.state")
local Strip = require("titan.strip")

local T = {}

local asked = 0 -- open_space requests sent; only the newest one's answer moves the view

local function space_by(id)
  for _, sp in ipairs(State.spaces) do
    if sp.id == id then
      return sp
    end
  end
end

-- Whether Spaces have tab pages of their own.
function T.on()
  return Config.values.space_tabs ~= false and not Config.neorex()
end

-- A window of tab page `tab` showing Space `sp`'s feed, and one showing
-- its prompt.
local function session_wins(tab, sp)
  local feed = sp and sp.agent and State.feeds[sp.agent]
  if not feed then
    return nil, nil
  end
  local fwin, pwin
  for _, win in ipairs(vim.api.nvim_tabpage_list_wins(tab)) do
    local buf = vim.api.nvim_win_get_buf(win)
    fwin = fwin or (buf == feed.buf and win) or nil
    pwin = pwin or (buf == feed.prompt and win) or nil
  end
  return fwin, pwin
end

-- The tab page marked as Space `id`'s.
local function marked_tab(id)
  for _, tab in ipairs(vim.api.nvim_list_tabpages()) do
    if vim.t[tab].titan_space == id then
      return tab
    end
  end
end

-- Space `id`'s tab page: the one marked with it, else one (of no other
-- Space) already showing its session, as after :restart, which forgets
-- the marks. That one is marked then.
function T.tab_of(id)
  local marked = marked_tab(id)
  if marked then
    return marked
  end
  local sp = space_by(id)
  for _, tab in ipairs(vim.api.nvim_list_tabpages()) do
    local fwin, pwin = session_wins(tab, sp)
    if (fwin or pwin) and vim.t[tab].titan_space == nil then
      vim.t[tab].titan_space = id
      return tab
    end
  end
end

-- The tab page deleted Space `sp` leaves: the one marked with it, else
-- (after :restart, which forgets the marks) an unmarked one in its
-- worktree showing its session. A tab page of yours with its session in a
-- split is in a folder of its own, and isn't it.
function T.left_by(sp)
  local marked = marked_tab(sp.id)
  if marked then
    return marked
  end
  for _, tab in ipairs(vim.api.nvim_list_tabpages()) do
    local fwin, pwin = session_wins(tab, sp)
    local dir = vim.fn.getcwd(-1, vim.api.nvim_tabpage_get_number(tab))
    local in_worktree = dir == sp.checkout or dir == sp.real
    if in_worktree and (fwin or pwin) and not vim.t[tab].titan_space then
      return tab
    end
  end
end

-- The tab page in view becomes Space `sp`'s, in folder `dir` when there is one.
local function mark(sp, dir)
  vim.t.titan_space = sp.id
  if dir and dir ~= "" and vim.fn.isdirectory(dir) == 1 then
    vim.cmd.tcd(vim.fn.fnameescape(dir))
  end
end

-- A new tab page for Space `sp`, in its worktree.
local function new_tab(sp, cwd)
  vim.cmd("tabnew")
  vim.bo.bufhidden = "wipe"
  mark(sp, sp.checkout or cwd)
end

-- Shows Space `sp`'s `session` (in folder `cwd`): in its tab page, made
-- now if it has none. `how.here`: a place was made for it (:tab, :vert,
-- :split Titan ...), and it opens there; `how.tab`: that place is a tab
-- page, which becomes the Space's when it has none.
function T.show(sp, session, cwd, how)
  if (how and how.here) or not T.on() then
    -- Asked before the session opens here: once it shows, this tab would
    -- look like the Space's tab already, and get no :tcd.
    local made, had = vim.api.nvim_get_current_tabpage(), marked_tab(sp.id)
    Sessions.open(session, cwd, how and how.here and { here = true } or nil)
    if how and how.tab and T.on() and vim.api.nvim_get_current_tabpage() == made and not had then
      mark(sp, sp.checkout or cwd)
    end
    return Strip.refresh()
  end
  local tab = T.tab_of(sp.id)
  if tab then
    vim.api.nvim_set_current_tabpage(tab)
  else
    new_tab(sp, cwd)
  end
  local _, pwin = session_wins(0, { agent = session })
  if pwin then
    vim.api.nvim_set_current_win(pwin)
    vim.cmd("startinsert!")
  else
    Sessions.open(session, cwd)
  end
  Strip.refresh()
end

-- Opens Space `id`: back to its tab page when its session is there, else
-- titand starts or finds its session and it is shown (T.show).
function T.open(id, how)
  asked = asked + 1
  local mine = asked
  local tab = not how and T.on() and T.tab_of(id)
  if tab then
    local fwin, pwin = session_wins(tab, space_by(id))
    if fwin or pwin then
      vim.api.nvim_set_current_tabpage(tab)
      return Strip.refresh()
    end
  end
  Client:request({ op = "open_space", space = id }, function(m)
    -- Two jumps in a row: the first's late answer doesn't move you back.
    if mine ~= asked or m.type ~= "created" then
      return
    end
    T.show(space_by(id) or { id = id }, m.session, m.cwd, how)
  end)
end

-- Goes to Space `id`'s tab page, when it has one; whether it did.
function T.to_tab(id)
  local tab = T.on() and T.tab_of(id)
  if not tab then
    return false
  end
  if tab ~= vim.api.nvim_get_current_tabpage() then
    vim.api.nvim_set_current_tabpage(tab)
  end
  return true
end

-- Goes to Space number `n`, as the strip numbers them.
function T.go(n, how)
  local sp = State.spaces[tonumber(n) or 0]
  if not sp then
    return vim.notify("Titan: no Space " .. tostring(n), vim.log.levels.WARN)
  end
  T.open(sp.id, how)
end

local function step(by)
  local count = #State.spaces
  if count == 0 then
    return vim.notify("Titan: no Spaces yet. :Titan space makes one.")
  end
  local _, n = Strip.in_view()
  n = n or (by > 0 and 0 or count + 1)
  T.go((n - 1 + by) % count + 1)
end

-- The Space after the one in view (the first when none is), round to the first.
function T.next()
  step(1)
end

-- The Space before the one in view (the last when none is), round to the last.
function T.prev()
  step(-1)
end

-- Back to the Space you were in before this one.
function T.last()
  local now = Strip.in_view()
  local id = Strip.last
  if not id or not space_by(id) or (now and now.id == id) then
    return vim.notify("Titan: no Space to go back to", vim.log.levels.WARN)
  end
  T.open(id)
end

-- :Titan's list opens a Space's session as the Space.
Sessions.open_space = function(id)
  T.open(id)
end

return T
