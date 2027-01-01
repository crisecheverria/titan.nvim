-- After a Space is deleted: its tab page goes, and nothing stays in a
-- worktree that is gone, so a session file (:restart) loads whole.
-- Headless, without titand: the lists are given by hand.
-- nvim --headless -u NONE -l test/tidy.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
vim.o.lines = 50
vim.o.sessionoptions = "blank,buffers,curdir,folds,help,tabpages,winsize,terminal"
local titan = require("titan")
titan.setup({ cmd = false, tools = false, notify = false, socket = vim.fn.tempname(), view = "feed" })
local C = titan._state()
local listed = require("titan.tidy").listed
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end
local notes = {}
vim.notify = function(msg) notes[#notes + 1] = msg end
C.request = function(_, op, cb)
  if op.op == "open_space" and cb then
    for _, s in ipairs(C.spaces) do
      if s.id == op.space then cb({ type = "created", session = s.agent, cwd = s.checkout }) end
    end
  end
end

local root = vim.fn.resolve(vim.fn.tempname())
local project = root .. "/project"
vim.fn.mkdir(project, "p")
local home = vim.fn.getcwd(-1, -1)
local bcd = vim.fn.exists(":bcd") == 2

local function space(id)
  local dir = root .. "/project.worktrees/space-" .. id
  vim.fn.mkdir(dir, "p")
  return { id = id, name = "Space " .. id, agent = "a" .. id, project = project, checkout = dir }
end
local function hear(spaces)
  C.spaces = spaces
  listed(spaces)
end
local function rm(sp) vim.fn.delete(sp.checkout, "rf") end
local function tab_of(sp)
  return vim.iter(vim.api.nvim_list_tabpages()):find(function(t) return vim.t[t].titan_space == sp.id end)
end
local function tabs() return #vim.api.nvim_list_tabpages() end
local function dir_of(tab) return vim.fn.getcwd(-1, vim.api.nvim_tabpage_get_number(tab)) end
-- Starts over: these Spaces, a tab page each, and the first tab in view.
local function start(...)
  vim.cmd("silent! tabonly! | silent! only! | enew!")
  for _, f in pairs(C.feeds) do f:close() end
  C.feeds = {}
  local spaces = vim.tbl_map(space, { ... })
  hear(spaces)
  for _, sp in ipairs(spaces) do
    titan.open_space(sp.id)
    vim.cmd("stopinsert")
  end
  vim.cmd("tabfirst")
  notes = {}
  return spaces
end
-- What :restart does: the session saved to a file, whose folders are listed.
local function saved()
  local file = vim.fn.tempname() .. ".vim"
  vim.cmd("mksession! " .. vim.fn.fnameescape(file))
  return file, table.concat(vim.fn.readfile(file), "\n")
end

-- That file loaded in a Neovim of its own, as :restart does: what went
-- wrong ("" for nothing), and each tab page's folder.
local function load(file)
  local out = vim.fn.tempname()
  local script = vim.fn.tempname() .. ".lua"
  vim.fn.writefile({
    ("local ok, err = pcall(vim.cmd, 'source %s')"):format(file),
    "local dirs = {}",
    "for n = 1, vim.fn.tabpagenr('$') do dirs[n] = vim.fn.getcwd(-1, n) end",
    ("vim.fn.writefile({ vim.json.encode({ err = ok and '' or tostring(err), dirs = dirs }) }, '%s')"):format(out),
    "vim.cmd('qa!')",
  }, script)
  vim.system({ vim.v.progpath, "--headless", "-u", "NONE", "-i", "NONE", "-n", "-c", "luafile " .. script }):wait(10000)
  local m = vim.json.decode(vim.fn.readfile(out)[1])
  return m.err, m.dirs
end

-- Deleted with its worktree, from another tab.
local s = start("1", "2", "3")
local first = vim.api.nvim_get_current_tabpage()
local _, text = saved()
check(tabs() == 4 and text:find("space-1", 1, true) ~= nil, "three Spaces in tab pages, saved with their folders")
rm(s[1])
local broken = saved()
local err, dirs = load(broken)
check(err:find("E344", 1, true) ~= nil and dirs[4] ~= s[3].checkout, "a worktree gone and its tab page still there: the session file fails, as :restart did: " .. err)

s = start("1", "2", "3")
first = vim.api.nvim_get_current_tabpage()
rm(s[1])
hear({ s[2], s[3] })
check(tabs() == 3 and tab_of(s[1]) == nil, "its tab page goes: " .. tabs())
check(tab_of(s[2]) and tab_of(s[3]), "the other Spaces' stay")
check(vim.api.nvim_get_current_tabpage() == first, "and you stay where you were")
check(C.feeds.a1 == nil, "its feed is forgotten")
local file
file, text = saved()
check(not text:find("space-1", 1, true), "nothing of it is in the session file")
err, dirs = load(file)
check(err == "" and #dirs == 3, "which loads whole: " .. err)
check(dirs[2] == s[2].checkout and dirs[3] == s[3].checkout, "each tab page in its folder: " .. vim.inspect(dirs))

-- From inside its own tab page.
s = start("1", "2")
titan.open_space("1")
rm(s[1])
hear({ s[2] })
check(tabs() == 2 and tab_of(s[1]) == nil, "deleted from its own tab page: it goes too")
check(vim.api.nvim_get_mode().mode == "n", "and you aren't left typing in another window")

-- Only the entry deleted: the tab page goes, its session's feed is kept.
s = start("1")
hear({})
check(tabs() == 1, "deleted, its worktree kept: its tab page goes")
check(C.feeds.a1 and vim.api.nvim_buf_is_valid(C.feeds.a1.buf), "its session is still open here, for :Titan")

-- After :restart the marks are forgotten.
s = start("1")
vim.t[tab_of(s[1])].titan_space = nil
rm(s[1])
hear({})
check(tabs() == 1, "a tab page with no mark, showing its session in its worktree, goes")

-- Your own tab page with its session in a split isn't the Space's.
s = start("1")
vim.cmd("vsplit")
vim.api.nvim_win_set_buf(0, C.feeds.a1.buf)
vim.t[tab_of(s[1])].titan_space = nil
vim.cmd("tablast | tabclose | tabfirst")
rm(s[1])
hear({})
check(tabs() == 1 and C.feeds.a1 and #vim.fn.win_findbuf(C.feeds.a1.buf) == 1, "its session in a split of your own tab page stays to read")
_, text = saved()
check(not text:find("space-1", 1, true) or not text:find("cd[^\n]*space%-1"), "but no longer in the folder that is gone")
if bcd then
  check(vim.fn.getcwd(-1, -1, C.feeds.a1.buf) == project, "its feed in the project's folder: " .. vim.fn.getcwd(-1, -1, C.feeds.a1.buf))
end

-- Unsaved changes in its tab page.
s = start("1")
vim.api.nvim_set_current_tabpage(tab_of(s[1]))
vim.cmd("aboveleft new " .. s[1].checkout .. "/draft.txt")
vim.api.nvim_buf_set_lines(0, 0, -1, false, { "not saved" })
local kept = vim.api.nvim_get_current_tabpage()
local draft = vim.api.nvim_get_current_buf()
rm(s[1])
hear({})
check(vim.api.nvim_tabpage_is_valid(kept) and #vim.fn.win_findbuf(draft) == 1, "a tab page with unsaved changes stays")
check(dir_of(kept) == project, "out of the folder that is gone, in the project's: " .. dir_of(kept))
check(notes[1] and notes[1]:find("not saved", 1, true), "and it says why: " .. vim.inspect(notes))
vim.bo[draft].modified = false
vim.api.nvim_buf_delete(draft, { force = true })

-- A tab page and a window of yours in the worktree, and the project gone too.
s = start("1")
s[1].project = root .. "/nowhere"
hear(s)
vim.cmd("tabnew | tcd " .. s[1].checkout)
local yours = vim.api.nvim_get_current_tabpage()
vim.cmd("tabnew | lcd " .. s[1].checkout)
local win = vim.api.nvim_get_current_win()
vim.cmd("tabfirst | tcd " .. home)
rm(s[1])
hear({})
check(vim.fn.getcwd() == home and vim.uv.cwd() == home, "the tab page in view keeps its folder: " .. vim.fn.getcwd())
local want = vim.fn.resolve(vim.fn.expand("~"))
check(vim.fn.resolve(dir_of(yours)) == want, "your own tab page in the worktree is moved out, home when the project is gone: " .. dir_of(yours))
vim.api.nvim_set_current_win(win)
check(vim.fn.resolve(vim.fn.getcwd()) == want, "and a window's own folder: " .. vim.fn.getcwd())
vim.cmd("tabfirst")
check(vim.fn.getcwd(-1, -1) == home, "Neovim's own folder is as it was: " .. vim.fn.getcwd(-1, -1))
check(vim.api.nvim_get_current_tabpage() == vim.api.nvim_list_tabpages()[1], "with the tab in view still in view")

-- The worktree gone, the Space still listed: its tab page stays, elsewhere.
s = start("1")
rm(s[1])
s[1].gone = true
hear(s)
check(tab_of(s[1]) and dir_of(tab_of(s[1])) == project, "a Space listed without its worktree keeps its tab page, in the project")
_, text = saved()
check(not text:find("cd[^\n]*space%-1"), "and nothing is saved in the folder that is gone")

-- A popup that can't be entered (a notice) is one of a tab page's windows
-- with no window number; one before a window of yours, with a folder there.
s = start("1")
vim.cmd("tabnew | lcd " .. s[1].checkout)
local own = vim.api.nvim_get_current_win()
local popup = vim.api.nvim_open_win(vim.api.nvim_create_buf(false, true), false, { relative = "editor", row = 1, col = 1, width = 5, height = 1, focusable = false })
rm(s[1])
local heard, why = pcall(hear, s)
check(heard, "a popup in view is no error: " .. tostring(why))
check(vim.api.nvim_win_call(own, vim.fn.getcwd) == project, "and the window beside it is moved out")
vim.api.nvim_win_close(popup, true)

-- The only tab page.
s = start("1")
vim.cmd("tabfirst | tabclose")
check(tabs() == 1 and tab_of(s[1]), "the Space's is the only tab page")
rm(s[1])
hear({})
check(tabs() == 1 and tab_of(s[1]) == nil and vim.api.nvim_buf_get_name(0) == "", "an empty one takes its place")
check(vim.fn.getcwd() == home, "in Neovim's own folder: " .. vim.fn.getcwd())

-- Connecting again, maybe to another titand with other Spaces.
local function hello()
  for i = 1, 20 do
    local name, f = debug.getupvalue(listed, i)
    if name == "joined" then return debug.setupvalue(listed, i, true) end
    if not name then error("no joined: " .. tostring(f)) end
  end
end
s = start("1", "2")
rm(s[1])
hello()
hear({})
check(tab_of(s[1]) == nil and tab_of(s[2]) ~= nil, "the first list after connecting: only a Space whose worktree is gone loses its tab page")
hear({})
check(tab_of(s[2]) ~= nil, "and the next list takes nothing more")

-- space_tabs = false: no tab page is the Space's to close.
titan.setup({ space_tabs = false })
s = start("1")
rm(s[1])
hear({})
check(C.feeds.a1 and #vim.fn.win_findbuf(C.feeds.a1.buf) == 1, "space_tabs = false: its session stays in view")
_, text = saved()
check(not text:find("cd[^\n]*space%-1"), "but not in the folder that is gone")

vim.fn.delete(root, "rf")
print(failed == 0 and "all ok" or (failed .. " failed"))
vim.cmd(failed == 0 and "qa!" or "cq!")
