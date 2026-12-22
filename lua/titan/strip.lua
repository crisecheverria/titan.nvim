-- The Spaces strip for your tabline, the window title, and which Space is
-- in view. The strip is made again only when Spaces, sessions or the tab
-- in view change, so a tabline can ask for it at every redraw.

local Client = require("titan.client")
local Config = require("titan.config")
local List = require("titan.list")
local State = require("titan.state")

local M = {}

M.last = nil -- the id of the Space in view before the one in view now

local cache -- the strip as last made
local shown_id -- the id of the Space in view when it was made
local ours, saved -- the 'titlestring' set here, and the one from before it

-- Longest a Space's name is in the strip.
local NAME_MAX = 24

-- A Space's mark: worktree gone, needs you, working, error, ready or done,
-- not running.
M.mark = List.space_mark

-- Whether session `key`'s feed or prompt is in a window of the tab in view.
local function in_tab(key)
  local feed = key and State.feeds[key]
  if not feed then
    return false
  end
  for _, win in ipairs(vim.api.nvim_tabpage_list_wins(0)) do
    local buf = vim.api.nvim_win_get_buf(win)
    if buf == feed.buf or buf == feed.prompt then
      return true
    end
  end
  return false
end

-- The Space in view, and its number: the one whose session has the
-- cursor, else the one this tab page is for, else the first whose session
-- is in this tab. Nil when none.
function M.in_view()
  local feed = List.current_feed()
  local tab = vim.t.titan_space
  for _, test in ipairs({
    function(sp) return feed ~= nil and sp.agent == feed.key end,
    function(sp) return tab ~= nil and sp.id == tab end,
    function(sp) return in_tab(sp.agent) end,
  }) do
    for n, sp in ipairs(State.spaces) do
      if test(sp) then
        return sp, n
      end
    end
  end
end

-- `text` safe in a tabline or title: a % shows as itself.
local function plain(text)
  return (tostring(text):gsub("%%", "%%%%"))
end

local function short(name)
  if vim.fn.strchars(name) > NAME_MAX then
    return vim.fn.strcharpart(name, 0, NAME_MAX - 1) .. "…"
  end
  return name
end

local function make(current)
  if #State.spaces == 0 then
    return ""
  end
  local parts = {}
  local new = State.notes_new
  for n, sp in ipairs(State.spaces) do
    local mark = M.mark(sp) .. (new[sp.id] and "✎" or "")
    if current and sp.id == current.id then
      parts[#parts + 1] = ("%%#TitanSpaceCurrent# %d%s %s "):format(n, mark, plain(short(sp.name or sp.id)))
    else
      parts[#parts + 1] = ("%%#TitanSpace# %d%s "):format(n, mark)
    end
  end
  return table.concat(parts) .. "%*"
end

-- The window title while Space `sp` is in view: "Space: session title", or
-- just "Space" while the session's title is only the Space's name;
-- the one from before when none is, or space_title is off. A title set
-- by you (or another plugin) since is the one kept.
local function title(sp)
  if ours and vim.o.titlestring ~= ours then
    ours, saved = nil, nil
  end
  local want
  if sp and Config.values.space_title then
    local name = sp.name or sp.id
    local s = sp.agent and List.by_key(sp.agent)
    local said = s and type(s.title) == "string" and s.title or nil
    -- A Space's session is first named after it ("Space: name"): no need to
    -- say the name twice.
    if said and (said == name or said == "Space: " .. name) then
      said = nil
    end
    want = plain(name) .. (said and (": " .. plain(said)) or "")
  end
  if want then
    if not ours then
      saved = vim.o.titlestring
    end
    if vim.o.titlestring ~= want then
      vim.o.titlestring = want
    end
    ours = want
  elseif ours then
    vim.o.titlestring = saved or ""
    ours, saved = nil, nil
  end
end

-- Makes the strip again, redraws the tabline when it changed, and sets the
-- window title.
function M.refresh()
  local sp = M.in_view()
  local id = sp and sp.id
  if id ~= shown_id then
    if shown_id then
      M.last = shown_id
    end
    shown_id = id
  end
  local strip = make(sp)
  if strip ~= cache then
    cache = strip
    vim.cmd("redrawtabline")
  end
  title(sp)
end

-- The strip, for a tabline: each Space by number with its mark, the one in
-- view with its name too.
function M.tabline()
  if not cache then
    cache = make(M.in_view())
  end
  return cache
end

local function colors()
  vim.api.nvim_set_hl(0, "TitanSpace", { link = "TabLine", default = true })
  vim.api.nvim_set_hl(0, "TitanSpaceCurrent", { link = "TabLineSel", default = true })
end
colors()

local group = vim.api.nvim_create_augroup("titan_strip", { clear = true })
vim.api.nvim_create_autocmd("ColorScheme", { group = group, callback = colors })
vim.api.nvim_create_autocmd({ "TabEnter", "BufEnter", "TabClosed" }, {
  group = group,
  callback = function()
    M.refresh()
  end,
})
Client.on("spaces", M.refresh)
Client.on("sessions", M.refresh)
-- space_title = false in a later setup() puts the title back.
Config.apply(function()
  M.refresh()
end)

return M
