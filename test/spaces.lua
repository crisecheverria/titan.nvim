-- Spaces on screen: the strip for the tabline, a tab page for each Space,
-- going from one to another, the keys and the window title.
-- Headless, without titand: the Spaces are set by hand, and open_space is
-- answered here.
-- nvim --headless -u NONE -l test/spaces.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
-- 'columns' stays: with no screen attached, Neovim 0.11 writes outside its
-- grid when the strip redraws the tabline after it changed, and crashes.
vim.o.lines = 50
local titan = require("titan")
titan.setup({ cmd = false, tools = false, notify = false, socket = vim.fn.tempname(), view = "feed" })
local C = titan._state()
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end
local notes = {}
vim.notify = function(msg) notes[#notes + 1] = msg end

-- titand's answers: open_space gives the Space's session and folder; held
-- back while `hold` is set, to answer later.
local hold, held, sent = false, {}, {}
C.request = function(_, op, cb)
  sent[#sent + 1] = op
  if op.op == "open_space" and cb then
    local sp
    for _, s in ipairs(C.spaces) do
      if s.id == op.space then sp = s end
    end
    -- A Space not running gets a new session, as titand starts one.
    local answer = { type = "created", session = sp.agent or ("new-" .. sp.id), cwd = sp.checkout }
    if hold then
      held[#held + 1] = function() cb(answer) end
    else
      cb(answer)
    end
  end
end
-- A message from titand: in the state, then the strip told, as client.lua
-- does (test/check.lua hears them from a real titand).
local function hear(m)
  C.sessions = m.type == "sessions" and m.sessions or C.sessions
  C.spaces = m.type == "spaces" and m.spaces or C.spaces
  require("titan.strip").refresh()
end

local strip = require("titan.strip")
check(titan.tabline_spaces() == "", "no Spaces: the strip is empty")

local first_dir = vim.fn.getcwd(-1, 0)
local root = vim.fn.tempname()
local function dir(name)
  local d = root .. "/" .. name
  vim.fn.mkdir(d, "p")
  return vim.fn.resolve(d)
end
C.sessions = {
  { key = "a2", title = "Fix the 100% bug" },
  { key = "a3", title = "Working away" },
  { key = "a4", title = "All done" },
}
hear({ type = "spaces", spaces = {
  { id = "s1", name = "Gone one", gone = true },
  { id = "s2", name = "Needs 100%", agent = "a2", needs_you = true, state = "blocked", checkout = dir("two") },
  { id = "s3", name = "Busy", agent = "a3", state = "working", checkout = dir("three") },
  { id = "s4", name = "Ready", agent = "a4", state = "idle", checkout = dir("four") },
  { id = "s5", name = "Stopped", checkout = dir("five") },
} })

-- The strip as drawn: its text, and the highlight each part starts with.
local function drawn()
  local r = vim.api.nvim_eval_statusline(titan.tabline_spaces(), { use_tabline = true, highlights = true })
  local groups = {}
  for _, h in ipairs(r.highlights) do groups[#groups + 1] = h.group end
  return r.str, groups
end
local text, groups = drawn()
check(text == " 1✗  2⚑  3…  4✓  5○ ", "each Space by number with its mark: '" .. text .. "'")
check(groups[1] == "TitanSpace", "under TitanSpace: " .. vim.inspect(groups))
check(titan.tabline_spaces() == titan.tabline_spaces(), "the same string when nothing changed")

-- Opening a Space: a tab page of its own, in its worktree.
check(#vim.api.nvim_list_tabpages() == 1, "one tab page to start with")
titan.open_space("s2")
vim.cmd("stopinsert")
local tab2 = vim.api.nvim_get_current_tabpage()
check(#vim.api.nvim_list_tabpages() == 2, "open_space makes a tab page")
check(vim.t.titan_space == "s2", "marked with the Space's id")
check(vim.fn.getcwd(-1, 0) == C.spaces[2].checkout, "in its worktree: " .. vim.fn.getcwd(-1, 0))
check(vim.fn.getcwd(-1, 1) == first_dir, "the first tab keeps its folder: " .. vim.fn.getcwd(-1, 1))
check(C.feeds.a2 and #vim.fn.win_findbuf(C.feeds.a2.buf) == 1, "its session is shown there")
text, groups = drawn()
check(text == " 1✗  2⚑ Needs 100%  3…  4✓  5○ ", "the Space in view has its name too, % as it is: '" .. text .. "'")
check(vim.tbl_contains(groups, "TitanSpaceCurrent"), "under TitanSpaceCurrent: " .. vim.inspect(groups))
check(vim.o.titlestring == "Needs 100%%: Fix the 100%% bug", "the window title: " .. vim.o.titlestring)

-- Changes come in: a new strip.
local before = titan.tabline_spaces()
C.spaces[3].state = "idle"
hear({ type = "spaces", spaces = C.spaces })
check(titan.tabline_spaces() ~= before and titan.tabline_spaces():find("3✓", 1, true), "a spaces message makes it again")
before = titan.tabline_spaces()
C.spaces[3].state = "working"
hear({ type = "sessions", sessions = C.sessions })
check(titan.tabline_spaces() ~= before, "and a sessions message")

-- Back in the first tab, then the Space again: back to its tab, none made.
vim.cmd("tabfirst")
check(not titan.tabline_spaces():find("Needs", 1, true), "a tab change: no Space in view, no name")
local was = sent
sent = {}
titan.open_space("s2")
check(vim.api.nvim_get_current_tabpage() == tab2 and #vim.api.nvim_list_tabpages() == 2, "opening it again goes back to its tab, none made")
check(#sent == 0, "without asking titand")
sent = was

-- Going by number, next, before, last.
vim.cmd("Titan space 3")
vim.cmd("stopinsert")
local tab3 = vim.api.nvim_get_current_tabpage()
check(vim.t.titan_space == "s3" and #vim.api.nvim_list_tabpages() == 3, ":Titan space 3: Space 3's tab")
check(vim.o.titlestring == "Busy: Working away", "the title follows: " .. vim.o.titlestring)
C.sessions[2].title = "Space: Busy"
hear({ type = "sessions", sessions = C.sessions })
check(vim.o.titlestring == "Busy", "a session named after its Space: the name once: " .. vim.o.titlestring)
C.sessions[2].title = "Working away"
hear({ type = "sessions", sessions = C.sessions })
vim.cmd("Titan space last")
check(vim.api.nvim_get_current_tabpage() == tab2, ":Titan space last: back to Space 2")
vim.cmd("Titan space next")
check(vim.api.nvim_get_current_tabpage() == tab3, ":Titan space next: Space 3")
vim.cmd("Titan space prev")
check(vim.api.nvim_get_current_tabpage() == tab2, ":Titan space prev: Space 2")
titan.go_space(5)
vim.cmd("stopinsert")
local tab5 = vim.api.nvim_get_current_tabpage()
check(vim.t.titan_space == "s5", "go_space(5)")
titan.next_space()
vim.cmd("stopinsert")
check(vim.t.titan_space == "s1", "next_space after the last: round to the first: " .. tostring(vim.t.titan_space))
titan.prev_space()
check(vim.api.nvim_get_current_tabpage() == tab5, "prev_space before the first: round to the last")
titan.last_space()
check(vim.t.titan_space == "s1", "last_space")
local tabs = #vim.api.nvim_list_tabpages()
-- :tab and :vert make no empty place first: next goes from the Space in view.
vim.cmd("tab Titan space next")
vim.cmd("stopinsert")
check(#vim.api.nvim_list_tabpages() == tabs and vim.t.titan_space == "s2", ":tab Titan space next: Space 2, no empty tab: " .. #vim.api.nvim_list_tabpages() .. " " .. tostring(vim.t.titan_space))
local wins = #vim.api.nvim_tabpage_list_wins(0)
vim.cmd("vert Titan space prev")
vim.cmd("stopinsert")
check(#vim.api.nvim_list_tabpages() == tabs and vim.t.titan_space == "s1", ":vert Titan space prev: back to Space 1, no split: " .. tostring(vim.t.titan_space))
check(#vim.api.nvim_tabpage_list_wins(0) <= wins + 1, "and no split left in Space 2's tab")
notes = {}
vim.cmd("Titan space 9")
check(#vim.api.nvim_list_tabpages() == tabs and vim.t.titan_space == "s1", ":Titan space 9: nothing moves")
check(notes[1] and notes[1]:find("no Space 9", 1, true), "and it says so: " .. vim.inspect(notes))
notes = {}
vim.cmd("Titan space some words")
check(notes[1] and notes[1]:find("no :Titan space some words", 1, true), "other words: no such subcommand: " .. vim.inspect(notes))
-- :Titan space new: a new Space, as :Titan space; and it completes.
local Spaces = require("titan.spaces")
local made, real_new = 0, Spaces.new_space
Spaces.new_space = function() made = made + 1 end
vim.cmd("Titan space new")
vim.cmd("Titan space")
Spaces.new_space = real_new
check(made == 2, ":Titan space new and :Titan space both make a Space: " .. made)
check(vim.tbl_contains(vim.fn.getcompletion("Titan space ne", "cmdline"), "new"), ":Titan space completes new: " .. vim.inspect(vim.fn.getcompletion("Titan space ne", "cmdline")))

-- Two jumps in a row, the first answered late: you end on the second.
-- Space 1's tab closed first, so both ask titand.
vim.api.nvim_set_current_tabpage(tab2)
for _, t in ipairs(vim.api.nvim_list_tabpages()) do
  if vim.t[t].titan_space == "s1" then vim.cmd(vim.api.nvim_tabpage_get_number(t) .. "tabclose") end
end
local function tab_for(id)
  return vim.iter(vim.api.nvim_list_tabpages()):find(function(t) return vim.t[t].titan_space == id end)
end
hold = true
titan.go_space(4)
titan.go_space(1)
check(#held == 2, "both asked titand")
held[2]()
held[1]()
held, hold = {}, false
vim.cmd("stopinsert")
check(vim.t.titan_space == "s1", "the late answer doesn't move you back: " .. tostring(vim.t.titan_space))
check(tab_for("s4") == nil, "and makes no tab for it")
-- And a jump to a Space whose tab is open, after one still asking.
hold = true
titan.go_space(4)
titan.go_space(3)
check(#held == 1 and vim.api.nvim_get_current_tabpage() == tab3, "a Space with its tab open is gone to at once")
held[1]()
held, hold = {}, false
check(vim.api.nvim_get_current_tabpage() == tab3 and tab_for("s4") == nil, "the late answer before it doesn't move you")

-- :Titan board from a file in a Space's tab: that Space's board.
vim.cmd("tabnew")
vim.cmd("edit " .. vim.fn.tempname() .. ".txt")
local plain_tab = vim.api.nvim_get_current_tabpage()
vim.api.nvim_set_current_tabpage(tab2)
vim.cmd("wincmd t")
vim.cmd("aboveleft new")
vim.cmd("Titan board")
check(vim.api.nvim_buf_get_name(0):find("titan://board/Needs 100%", 1, true) ~= nil, ":Titan board in a Space's tab: its board: " .. vim.api.nvim_buf_get_name(0))
vim.cmd("close")
vim.cmd("close")
-- From another tab, board(id) goes to the Space's tab first.
vim.api.nvim_set_current_tabpage(plain_tab)
titan.board("s3")
check(vim.api.nvim_get_current_tabpage() == tab3, "board(id) opens in the Space's tab")
vim.cmd("close")

-- The title: the one from before comes back with no Space in view.
vim.api.nvim_set_current_tabpage(plain_tab)
check(vim.o.titlestring == "", "no Space in view: the title from before: '" .. vim.o.titlestring .. "'")
vim.o.titlestring = "mine"
vim.api.nvim_set_current_tabpage(tab2)
check(vim.o.titlestring:find("Needs", 1, true) == 1, "a Space's tab: its title")
vim.api.nvim_set_current_tabpage(plain_tab)
check(vim.o.titlestring == "mine", "your own comes back: " .. vim.o.titlestring)
check(vim.o.title == false, "'title' itself is never changed")
titan.setup({ space_title = false })
vim.api.nvim_set_current_tabpage(tab2)
check(vim.o.titlestring == "mine", "space_title = false: left alone")
titan.setup({ space_title = true })

-- A tab showing the Space's session with no mark (as after :restart) is
-- taken as its tab.
vim.t[tab3].titan_space = nil
vim.api.nvim_set_current_tabpage(plain_tab)
tabs = #vim.api.nvim_list_tabpages()
titan.open_space("s3")
check(vim.api.nvim_get_current_tabpage() == tab3 and #vim.api.nvim_list_tabpages() == tabs, "a tab already showing its session is its tab: none made")
check(vim.t[tab3].titan_space == "s3", "and is marked")

-- :vert Titan spaces: in the split made, no tab.
vim.ui.select = function(items, _, done) done(items[4]) end
vim.api.nvim_set_current_tabpage(plain_tab)
tabs = #vim.api.nvim_list_tabpages()
local wins = #vim.api.nvim_tabpage_list_wins(0)
vim.cmd("vert Titan spaces")
vim.cmd("stopinsert")
check(#vim.api.nvim_list_tabpages() == tabs and vim.api.nvim_get_current_tabpage() == plain_tab, ":vert Titan spaces: no tab made")
check(#vim.fn.win_findbuf(C.feeds.a4.buf) == 1 and #vim.api.nvim_tabpage_list_wins(0) > wins, "the Space opens in the split")
-- :tab Titan spaces for a Space with no tab: that tab becomes its tab.
vim.ui.select = function(items, _, done) done(items[5]) end
local s5 = nil
for _, t in ipairs(vim.api.nvim_list_tabpages()) do
  if vim.t[t].titan_space == "s5" then s5 = t end
end
vim.api.nvim_set_current_tabpage(s5)
vim.cmd("tabclose")
vim.api.nvim_set_current_tabpage(plain_tab)
tabs = #vim.api.nvim_list_tabpages()
vim.cmd("tab Titan spaces")
vim.cmd("stopinsert")
check(#vim.api.nvim_list_tabpages() == tabs + 1 and vim.t.titan_space == "s5", ":tab Titan spaces: one tab made, the Space's")
check(vim.fn.getcwd(-1, 0) == C.spaces[5].checkout, "in its worktree: " .. vim.fn.getcwd(-1, 0))
-- The same for a Space whose session runs but has no tab: the tab :tab
-- made is its tab, in its worktree (it showed the session before it was
-- marked, so it was once taken as the Space's tab with no :tcd).
for _, t in ipairs(vim.api.nvim_list_tabpages()) do
  if vim.t[t].titan_space == "s4" then
    vim.api.nvim_set_current_tabpage(t)
    vim.cmd("tabclose")
  end
end
for _, buf in ipairs({ C.feeds.a4.buf, C.feeds.a4.prompt }) do
  for _, win in ipairs(vim.fn.win_findbuf(buf)) do
    vim.api.nvim_win_close(win, true)
  end
end
vim.ui.select = function(items, _, done) done(items[4]) end
vim.api.nvim_set_current_tabpage(plain_tab)
tabs = #vim.api.nvim_list_tabpages()
vim.cmd("tab Titan spaces")
vim.cmd("stopinsert")
check(#vim.api.nvim_list_tabpages() == tabs + 1 and vim.t.titan_space == "s4", ":tab Titan spaces on a running Space: the tab made is its tab: " .. tostring(vim.t.titan_space))
check(vim.fn.getcwd(-1, 0) == C.spaces[4].checkout, "in its worktree: " .. vim.fn.getcwd(-1, 0))

-- space_tabs = false, or under neorex: no tab page, the session opens in place.
vim.cmd("tabonly")
vim.cmd("only")
vim.cmd("enew")
titan.setup({ space_tabs = false })
titan.open_space("s2")
vim.cmd("stopinsert")
check(#vim.api.nvim_list_tabpages() == 1, "space_tabs = false: no tab made")
check(#vim.fn.win_findbuf(C.feeds.a2.buf) == 1, "the session opens in place")
titan.setup({ space_tabs = true })
vim.g.neorex = true
vim.cmd("only")
vim.cmd("enew")
titan.go_space(3)
vim.cmd("stopinsert")
check(#vim.api.nvim_list_tabpages() == 1 and #vim.fn.win_findbuf(C.feeds.a3.buf) == 1, "under neorex: no tab made, opened in place")
vim.g.neorex = nil

-- The keys, when on.
titan.setup({ space_keys = true })
vim.cmd("enew")
vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<C-2>", true, false, true), "x", false)
vim.cmd("stopinsert")
check(vim.t.titan_space == "s2", "<C-2>: Space 2's tab: " .. tostring(vim.t.titan_space))

-- :Titan's list: the Spaces first by number, without "Space: ", then other
-- sessions, and last the session of a Space since deleted.
hold = false
local sessions_before = C.sessions
C.sessions = vim.list_extend(vim.deepcopy(sessions_before), {
  { key = "p1", title = "Plain one", state = "done", cwd = vim.env.HOME .. "/notes", updated = 50 },
  { key = "o1", title = "Space: Old one", state = "error", cwd = root .. "/proj.worktrees/space-old-one", updated = 60 },
})
for _, s in ipairs(C.sessions) do
  if s.key == "a3" or s.key == "a4" then s.title = "Space: " .. (s.key == "a3" and "Busy" or "Ready") end
end
local rows, picked
vim.ui.select = function(items, opts, done)
  rows = vim.tbl_map(opts.format_item, items)
  for _, i in ipairs(items) do
    if picked and opts.format_item(i):find(picked, 1, true) then return done(i) end
  end
  done(nil)
end
vim.cmd("tabfirst")
titan.pick()
check(rows[1]:find("^2") and rows[1]:find("Needs 100%", 1, true), "needs you first, with its Space number: " .. rows[1])
check(rows[2]:find("^3 …  Busy") and rows[3]:find("^4 ✓  Ready"), "then the Spaces by number, named without \"Space: \": " .. vim.inspect(rows))
check(rows[4]:find("Plain one", 1, true) and rows[4]:find("~/notes", 1, true), "then the other sessions, home as ~: " .. rows[4])
check(rows[#rows]:find("Old one", 1, true) and not rows[#rows]:find("Space: Old", 1, true)
  and rows[#rows]:find("proj · space-old-one", 1, true) and rows[#rows]:find("Space deleted$"),
  "last a deleted Space's session, its worktree as project · folder: " .. rows[#rows])
local col = vim.fn.strdisplaywidth(rows[2]:match("^(.-)idle") or rows[2]:match("^(.-)working") or "")
check(vim.fn.strdisplaywidth(rows[4]:match("^(.-)done") or "") == col, "the columns line up: " .. vim.inspect(rows))
picked = "Ready"
titan.pick()
check(vim.t.titan_space == "s4", "a Space picked goes to its tab page: " .. tostring(vim.t.titan_space))
C.sessions = sessions_before

-- No Spaces left: the strip is empty again.
hear({ type = "spaces", spaces = {} })
check(titan.tabline_spaces() == "", "no Spaces: empty again")
check(strip.in_view() == nil, "and none in view")

print(failed == 0 and "all ok" or (failed .. " failed"))
vim.cmd(failed == 0 and "qa!" or "cq!")
