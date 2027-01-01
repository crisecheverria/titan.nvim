-- A Space's note: where it goes, its template, and saving sending only what
-- changed under ## Steer. Headless, without titand.
-- nvim --headless -u NONE -l test/notes.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
-- 'columns' stays: with no screen attached, Neovim 0.11 writes outside its
-- grid when the strip redraws the tabline after it changed, and crashes.
vim.o.lines = 50
local root = vim.fn.resolve(vim.fn.tempname())
local titan = require("titan")
titan.setup({
  cmd = false, tools = false, notify = false, socket = vim.fn.tempname(), view = "feed",
  space_notes = { folder = root .. "/notes", groups = { { root .. "/work", "work" }, { root .. "/home", "home" } } },
})
local C = titan._state()
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end
vim.notify = function() end
local sent = {}
C.request = function(_, op) sent[#sent + 1] = op end

local Notes = require("titan.notes")
local sp = { id = "sp1", name = "Docs Site", goal = "DOC-42 the docs site", project = root .. "/work/site", agent = "a1" }
C.spaces = { sp, { id = "sp2", name = "Other", project = "/elsewhere/x" } }

local path = Notes.path(sp)
check(path == root .. "/notes/work/site/docs-site.md", "the note goes under its group and project folder")
check(Notes.path(C.spaces[2]):match("/notes/other/x/other%.md$") ~= nil, "a project in no group goes under other")

titan.note("sp1")
local lines = vim.fn.readfile(path)
local text = table.concat(lines, "\n")
check(text:match("^%-%-%-\nid: ink%-%w+\n") ~= nil and text:match("\n%- work\n%- site\n%- DOC%-42\n") ~= nil, "the template has Notas' frontmatter and the Jira key as a tag")
check(text:match("## Goal\n\nDOC%-42 the docs site") and text:match("## Steer") and text:match("## Plan") and text:match("## Log") and text:match("## Decisions"), "and its sections")
check(vim.api.nvim_buf_get_name(0) == path, ":Titan note opens it")

local function steer(add)
  local buf = vim.api.nvim_get_current_buf()
  local at = vim.fn.search("^## Steer", "nw")
  vim.api.nvim_buf_set_lines(buf, at, at, false, add)
  vim.cmd("silent write")
end

steer({ "Build the page with the design system.", "Use code search for the API." })
check(#sent == 1 and sent[1].op == "queue" and sent[1].session == "a1", "saving a change under Steer queues it for the Space's session")
check(sent[1].text:match("Build the page") and sent[1].text:match("Use code search") and sent[1].text:find(path, 1, true), "with the new lines and the note's path")

vim.cmd("silent write")
check(#sent == 1, "saving with Steer unchanged sends nothing")

steer({ "Then add the tests." })
check(#sent == 2 and sent[2].text:match("Then add the tests") and not sent[2].text:match("Build the page"), "the next save sends only what is new")

local buf = vim.api.nvim_get_current_buf()
local plan = vim.fn.search("^## Plan", "nw")
vim.api.nvim_buf_set_lines(buf, plan, plan, false, { "- [ ] a step" })
vim.cmd("silent write")
check(#sent == 2, "a change outside Steer sends nothing")

-- Steering saved while the session isn't running waits for it, also when
-- the note is read again meanwhile (the session writes its log there).
local function rewrite(add)
  local on_disk = vim.fn.readfile(path)
  vim.list_extend(on_disk, add)
  vim.fn.writefile(on_disk, path)
  vim.cmd("silent edit!")
end
sp.agent = nil
steer({ "Use Postgres." })
check(#sent == 2, "with no session running, saving sends nothing yet")
rewrite({ "- started" })
sp.agent = "a1"
vim.cmd("silent write")
check(vim.inspect(sent[3]):find("## Steer):\\n\\nUse Postgres.\\n\\nKeep", 1, true) ~= nil, "it goes at the next save once one runs, though the note was read again")
rewrite({ "- more" })
vim.cmd("silent write")
check(#sent == 3, "and only once")

-- One tab page for all (neorex, or space_tabs = false): the note hides when
-- another session shows, and comes back with its Space's.
titan.config.space_tabs = false
titan.config.follow_folder = false
vim.cmd("silent! only | enew")
C.sessions = { { key = "a1", title = "Docs" }, { key = "a2", title = "Two" } }
C.spaces[2].agent = "a2"
local function shown(p) return #vim.fn.win_findbuf(vim.fn.bufnr(p)) end
local other = Notes.path(C.spaces[2])
titan.open("a1")
titan.note("sp1")
check(shown(path) == 1, "the note shows beside its Space's session")
vim.api.nvim_buf_set_lines(0, -1, -1, false, { "not saved" })
titan.open("a2")
check(shown(path) == 0 and #vim.api.nvim_tabpage_list_wins(0) == 2, "opened from the note, another Space's session hides it")
check(table.concat(vim.api.nvim_buf_get_lines(vim.fn.bufnr(path), 0, -1, false), "\n"):find("not saved", 1, true) ~= nil and vim.bo[vim.fn.bufnr(path)].modified, "with what isn't saved kept")
titan.note("sp2")
titan.open("a1")
check(shown(path) == 1 and shown(other) == 0, "going back shows its own note, not the other's")
check(vim.api.nvim_get_current_buf() == C.feeds.a1.prompt, "with the prompt focused")
vim.api.nvim_win_close(vim.fn.win_findbuf(vim.fn.bufnr(path))[1], true)
titan.open("a2")
check(shown(other) == 1, "the other's comes back with it")
titan.open("a1")
check(shown(path) == 0, "a note you closed stays closed")
sp.agent = "a3"
C.sessions[3] = { key = "a3", title = "Docs again" }
titan.open("a2")
titan.note("sp1")
titan.open("a2")
titan.open("a3")
check(shown(path) == 1, "a Space with a new session gets its note back")

print(failed == 0 and "notes: all ok" or ("notes: " .. failed .. " failed"))
vim.cmd("silent! %bwipeout!")
vim.fn.delete(root, "rf")
os.exit(failed == 0 and 0 or 1)
