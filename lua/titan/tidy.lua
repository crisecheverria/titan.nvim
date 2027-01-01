-- After a Space is deleted, here or from another client: its tab page goes.
-- And nothing here stays in a worktree that is gone: :restart saves each
-- tab page's folder, and stops at the first it can't find, with the tab
-- pages after it left empty.

local Client = require("titan.client")
local State = require("titan.state")
local Strip = require("titan.strip")
local Tabs = require("titan.tabs")

local known = {} -- a Space's id -> what the last list said of it
local joined = false -- the next list is the first since connecting

local function is_dir(dir)
  return dir ~= nil and dir ~= "" and vim.fn.isdirectory(dir) == 1
end

local function under(path, dir)
  return path == dir or path:sub(1, #dir + 1) == dir .. "/"
end

local function cd(how, dir)
  vim.cmd[how](vim.fn.fnameescape(dir))
end

-- Whether `path` is in Space `sp`'s worktree, by either name it goes by.
local function in_worktree(sp, path)
  return (sp.checkout and under(path, sp.checkout)) or (sp.real and under(path, sp.real)) or false
end

-- Takes tab page `tab`, and each window in it with a folder of its own,
-- out of Space `sp`'s worktree to folder `to`.
local function move_tab(sp, to, tab)
  local n = vim.api.nvim_tabpage_get_number(tab)
  local function there(w)
    return vim.fn.haslocaldir(w, n) == 1 and in_worktree(sp, vim.fn.getcwd(w, n))
  end
  if there(-1) then
    vim.api.nvim_win_call(vim.api.nvim_tabpage_get_win(tab), function() cd("tcd", to) end)
  end
  -- By id: a popup that can't be entered has no window number.
  for _, win in ipairs(vim.api.nvim_tabpage_list_wins(tab)) do
    if there(win) then
      vim.api.nvim_win_call(win, function() cd("lcd", to) end)
    end
  end
end

-- The same for the buffers with a folder of their own (:bcd, Neovim 0.13).
local function move_buffers(sp, to)
  if vim.fn.exists(":bcd") ~= 2 then
    return
  end
  for _, buf in ipairs(vim.api.nvim_list_bufs()) do
    if vim.fn.haslocaldir(-1, -1, buf) == 1 and in_worktree(sp, vim.fn.getcwd(-1, -1, buf)) then
      vim.api.nvim_buf_call(buf, function() cd("bcd", to) end)
    end
  end
end

-- Takes everything here out of Space `sp`'s worktree, now gone, to its
-- project's folder (home when that is gone too). On Neovim 0.11 a :tcd for
-- another tab page moves this one as well, until you leave it: back to
-- where it was.
local function move_out(sp)
  local to = is_dir(sp.project) and sp.project or vim.fn.expand("~")
  local before = vim.fn.getcwd()
  if in_worktree(sp, vim.fn.getcwd(-1, -1)) then
    vim.api.nvim_set_current_dir(to)
  end
  for _, tab in ipairs(vim.api.nvim_list_tabpages()) do
    move_tab(sp, to, tab)
  end
  move_buffers(sp, to)
  local here = in_worktree(sp, before) and to or before
  if vim.fn.getcwd() ~= here then
    vim.uv.chdir(here)
  end
end

-- Whether a window of `tab` has a file with changes you haven't saved.
local function unsaved(tab)
  return vim.iter(vim.api.nvim_tabpage_list_wins(tab)):any(function(win)
    local bo = vim.bo[vim.api.nvim_win_get_buf(win)]
    return bo.modified and bo.buftype == ""
  end)
end

-- Closes deleted Space `sp`'s tab page. One with unsaved changes stays,
-- no longer the Space's.
local function close_tab(sp)
  local tab = Tabs.left_by(sp)
  if not tab then
    return
  end
  if unsaved(tab) then
    vim.t[tab].titan_space = nil
    return vim.notify(("Titan: Space %s is deleted; its tab page stays, for the changes not saved there"):format(sp.name or sp.id), vim.log.levels.WARN)
  end
  if tab == vim.api.nvim_get_current_tabpage() then
    vim.cmd("stopinsert")
  end
  if #vim.api.nvim_list_tabpages() == 1 then
    -- The last one can't close: an empty one takes its place, in
    -- Neovim's own folder.
    vim.cmd("tabnew")
    cd("tcd", vim.fn.getcwd(-1, -1))
  end
  pcall(vim.cmd.tabclose, vim.api.nvim_tabpage_get_number(tab))
end

-- Its session ended with its worktree: the feed goes, unless you have it
-- in a window somewhere else.
local function close_feed(sp)
  local feed = sp.agent and State.feeds[sp.agent]
  if feed and #vim.fn.win_findbuf(feed.buf) == 0 then
    feed:close()
  end
end

-- Whether Space `sp` had a worktree, and it is gone.
local function lost_worktree(sp)
  return sp.checkout ~= nil and not is_dir(sp.checkout)
end

local function deleted(sp)
  if Tabs.on() then
    close_tab(sp)
  end
  if lost_worktree(sp) then
    if Tabs.on() then
      close_feed(sp)
    end
    move_out(sp)
  end
  Strip.refresh()
end

-- What to remember of Space `sp` (`was`: what was remembered before): its
-- session too once it has ended, and its worktree's real path, which can't
-- be asked for once it is gone.
local function remember(sp, was)
  was = was or {}
  return {
    id = sp.id,
    name = sp.name,
    agent = sp.agent or was.agent,
    project = sp.project,
    checkout = sp.checkout,
    real = sp.checkout and vim.uv.fs_realpath(sp.checkout) or was.real,
  }
end

-- The Spaces of `before` not in `now`. `first`: that list may be another
-- titand's, with Spaces of its own, and only a worktree that is gone says
-- a Space was deleted.
local function missing(before, now, first)
  return vim.iter(vim.tbl_values(before)):filter(function(sp)
    return not now[sp.id] and (not first or lost_worktree(sp))
  end):totable()
end

local function listed(spaces)
  local before, first = known, joined
  joined = false
  local now = {}
  for _, sp in ipairs(spaces or {}) do
    if sp.id then
      now[sp.id] = remember(sp, before[sp.id])
    end
  end
  known = now
  vim.iter(missing(before, now, first)):each(deleted)
  -- Still listed, its worktree deleted some other way.
  vim.iter(vim.tbl_values(now)):filter(lost_worktree):each(move_out)
end

Client.on("hello", function()
  joined = true
end)
Client.on("spaces", function(m)
  listed(m.spaces)
end)

return { listed = listed }
