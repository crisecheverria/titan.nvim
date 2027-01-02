-- Where titan.nvim asks (Rex's palette under neorex, else vim.ui), and what,
-- headless, without titand.
-- nvim --headless -u NONE -l test/palette.lua [neorex|elsewhere|stays|snacks]   (all without)
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
local titan = require("titan")
local C = titan._state()
local default_ask = titan.config.ask
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end

-- Runs `act` with a session in view, each question answered with the next of
-- `answers`: a row's number, typed text, or false to close it. Back: what
-- was asked, each { where, kind, opts, items }, and what titand was sent.
local function run(act, answers)
  local asked, sent = {}, {}
  local function asker(where, kind)
    if kind == "input" then
      return function(opts, done)
        asked[#asked + 1] = { where = where, kind = kind, opts = opts }
        done(answers[#asked] or nil)
      end
    end
    return function(items, opts, done)
      asked[#asked + 1] = { where = where, kind = kind, opts = opts, items = items }
      -- A row by its number, or a command's by its name.
      local answer = answers[#asked] or 0
      for n, i in ipairs(items) do
        if type(i) == "table" and i[1] == answer then answer = n end
      end
      done(items[answer])
    end
  end
  package.loaded["neorex.ui"] = { select = asker("Rex", "select"), input = asker("Rex", "input") }
  vim.ui.select, vim.ui.input = asker("Neovim", "select"), asker("Neovim", "input")
  C.request = function(_, msg) sent[#sent + 1] = msg end
  vim.cmd("silent! only | enew")
  C.feeds = { s1 = { key = "s1", buf = vim.api.nvim_get_current_buf(), status = { title = "Old name" } } }
  C.spaces = { { id = "sp1", name = "dark-mode", goal = "A dark theme", checkout = vim.env.HOME .. "/code/app.worktrees/space-dark-mode", branch = "space/dark-mode" } }
  act()
  return asked, sent
end

local function places(asked)
  return table.concat(vim.tbl_map(function(a) return a.where .. " " .. a.kind end, asked), ", ")
end
-- The rows as a place shows them: Rex's title and subtitle, else the label.
local function rows(a)
  local rex = a.where == "Rex" and a.opts.rex or nil
  return vim.tbl_map(function(i)
    if rex then
      local under = rex.subtitle(i)
      return rex.title(i) .. (under and (" / " .. under) or "")
    end
    return (a.opts.format_item or tostring)(i)
  end, a.items)
end

local dir = vim.fn.getcwd()

local function everything(where, name)
  for op, n in pairs({ model = 2, effort = 5, mode = 1 }) do
    local asked, sent = run(function() titan.set(op) end, { n })
    local want = ({ model = "opus", effort = "max", mode = "manual" })[op]
    check(places(asked) == where .. " select" and vim.deep_equal(sent, { { op = op, session = "s1", [op] = want } }),
      ("%s, :Titan %s lists in %s's, and the one picked is set: %s"):format(name, op, where, places(asked)))
    local _, none = run(function() titan.set(op) end, { false })
    check(#none == 0, name .. ", closing that list sets nothing")
  end

  local asked, sent = run(function() titan.rename() end, { "New name" })
  check(places(asked) == where .. " input" and asked[1].opts.default == "Old name"
    and vim.deep_equal(sent, { { op = "rename", session = "s1", title = "New name" } }),
    name .. ", :Titan rename asks there, the old name filled in: " .. places(asked))

  asked, sent = run(function() titan.new() end, { dir })
  check(places(asked) == where .. " input" and asked[1].opts.completion == "dir" and (asked[1].opts.default or "") ~= ""
    and #sent == 1 and sent[1].op == "new" and sent[1].cwd == dir,
    name .. ", :Titan new asks the folder there, Neovim's filled in: " .. places(asked))
  asked, sent = run(function() titan.new() end, { false })
  check(#asked == 1 and #sent == 0, name .. ", closing it starts nothing")

  asked, sent = run(function() titan.new_space() end, { "Night", "A dark theme", dir })
  check(places(asked) == table.concat({ where .. " input", where .. " input", where .. " input" }, ", ")
    and vim.deep_equal(sent, { { op = "new_space", name = "Night", goal = "A dark theme", folder = dir } }),
    name .. ", :Titan space asks name, goal and folder there: " .. places(asked))
  asked, sent = run(function() titan.new_space() end, { "Night", false })
  check(#asked == 2 and #sent == 0, name .. ", closing one of them makes no Space")

  asked, sent = run(function() titan.delete_space() end, { 1, 2 })
  check(places(asked) == where .. " select, " .. where .. " select"
    and vim.deep_equal(sent, { { op = "delete_space", space = "sp1", worktree = true } }),
    name .. ", :Titan space delete asks which and whether there: " .. places(asked))
  local del = asked[2] and rows(asked[2]) or {}
  if where == "Rex" then
    check(vim.deep_equal(del, {
      "Delete the Space only / Keeps its worktree and session",
      "Delete it and its worktree, uncommitted changes lost / Ends its session, space/dark-mode keeps its commits · ~/code/app.worktrees/space-dark-mode",
      "Don't delete",
    }), name .. ", its rows are short, the loss in the title: " .. vim.inspect(del))
  else
    check(#del == 3 and del[1] == "Delete the Space, keep its worktree and session"
      and del[2] == "Delete the Space and its worktree " .. vim.env.HOME .. "/code/app.worktrees/space-dark-mode (its session ends, uncommitted changes are lost, space/dark-mode keeps its commits)",
      name .. ", its rows say it whole, as before: " .. vim.inspect(del))
  end
  for _, no in ipairs({ 3, false }) do
    _, sent = run(function() titan.delete_space("sp1") end, { no })
    check(#sent == 0, name .. (no and ", \"Don't delete\"" or ", closing the list") .. " deletes nothing")
  end
end

-- :Titan commands: every subcommand, each said, and the one picked runs.
local function commands(where, name)
  require("titan.command")()
  local ran = 0
  local inbox = require("titan.inbox")
  local open = inbox.open
  inbox.open = function() ran = ran + 1 end
  local asked = run(function() vim.cmd("tab Titan commands") end, { "inbox" })
  inbox.open = open
  check(places(asked) == where .. " select" and ran == 1 and #vim.api.nvim_list_tabpages() == 1,
    name .. ", :Titan commands asks there and runs the one picked, with no tab left: " .. places(asked) .. " " .. ran)
  local said, off = {}, {}
  for _, c in ipairs(asked[1].items) do
    said[c[1]:match("^%S+")] = c[2] ~= ""
  end
  for _, sub in ipairs(vim.fn.getcompletion("Titan ", "cmdline")) do
    if sub ~= "commands" and not said[sub] then off[#off + 1] = sub end
  end
  check(#off == 0, name .. ", it lists every subcommand: missing " .. table.concat(off, " "))
end

-- What stays out of the palette under neorex: Claude's questions, a session
-- asking to run a command, and whatever a setup's own `ask` asks.
local function stays()
  local Q = require("titan.questions")
  local got
  local asked = run(function()
    Q.ask({
      { question = "Which database?", options = { { label = "SQLite" }, { label = "Postgres" } } },
      { question = "Which checks?", multi = true, options = { { label = "Unit" } } },
      { question = "Why?", options = {} },
    }, function(answers) got = answers end)
    vim.wait(2000, function() return got ~= nil end)
  end, { 1, 1, 3, "because" })
  check(places(asked) == "Neovim select, Neovim select, Neovim select, Neovim input"
    and vim.deep_equal(got, { ["Which database?"] = "SQLite", ["Which checks?"] = "Unit", ["Why?"] = "because" }),
    "under neorex, Claude's questions stay in Neovim: " .. places(asked) .. " " .. vim.inspect(got))

  -- The shell question comes over titand's socket: a fake one sends it.
  local dirname = vim.fn.tempname()
  vim.fn.mkdir(dirname, "p")
  local server, sock = vim.uv.new_pipe(false), dirname .. "/t.sock"
  assert(server:bind(sock))
  local client
  server:listen(1, function()
    client = vim.uv.new_pipe(false)
    server:accept(client)
    client:write(vim.json.encode({ type = "ask", ask = 7, text = "S1 wants to run `npm test`" }) .. "\n")
  end)
  titan.config.socket = sock
  local answered, sent = false, nil
  asked, sent = run(function()
    local request = C.request
    C.request = function(self, msg)
      answered = answered or msg.op == "answer"
      request(self, msg)
    end
    titan.connect()
    vim.wait(3000, function() return answered end)
  end, { 1 })
  local answer = vim.iter(sent):find(function(m) return m.op == "answer" end)
  check(places(asked) == "Neovim select" and asked[1].opts.prompt:find("npm test", 1, true) ~= nil
    and vim.deep_equal(answer, { op = "answer", ask = 7, answer = "once" }),
    "under neorex, a session asking to run a command stays in Neovim: " .. places(asked) .. " " .. vim.inspect(answer))
  C.pipe = nil

  local own
  titan.config.ask = function(prompt, choices, done) own = prompt; done(choices[1]) end
  asked, sent = run(function() titan.delete_space("sp1") end, {})
  check(#asked == 0 and own == "Titan · Delete Space dark-mode?" and vim.deep_equal(sent, { { op = "delete_space", space = "sp1", worktree = false } }),
    "under neorex, a setup's own `ask` still asks before deleting a Space: " .. tostring(own))
  titan.config.ask = default_ask
end

local only = arg[1]
if not only or only == "neorex" then
  vim.g.neorex = true
  everything("Rex", "under neorex")
  commands("Rex", "under neorex")
end
if not only or only == "stays" then
  vim.g.neorex = true
  stays()
end
if not only or only == "elsewhere" then
  vim.g.neorex = nil
  everything("Neovim", "outside neorex")
  commands("Neovim", "outside neorex")
  -- `neorex = false` in the setup turns neorex's ways off, these too.
  vim.g.neorex = true
  titan.config.neorex = false
  everything("Neovim", "with neorex = false")
end

-- Snacks' picker, when installed: the Spaces list says x/d delete in its
-- title, and x on a row asks to delete that Space, then the list is back
-- without it.
local function snacks_keys()
  local path = vim.fn.globpath(vim.fn.stdpath("data") .. "/site/pack/*/*", "snacks.nvim", false, true)[1]
    or vim.fn.globpath(vim.fn.stdpath("data") .. "/lazy", "snacks.nvim", false, true)[1]
  if not path then
    return print("skip Snacks isn't installed: x/d on the Spaces list not checked")
  end
  vim.g.neorex = nil
  vim.opt.rtp:prepend(path)
  require("snacks").setup({ picker = { enabled = true } })
  local asked, sent = {}, {}
  vim.ui.select = require("snacks").picker.select
  C.request = function(_, msg, cb)
    sent[#sent + 1] = msg
    if cb then cb({ type = "deleted" }) end
  end
  C.spaces = {
    { id = "sp1", name = "dark-mode", goal = "A dark theme", state = "idle" },
    { id = "sp2", name = "ai-lab", goal = "Try things", state = "idle" },
  }
  titan.config.ask = function(prompt, choices, done)
    asked[#asked + 1] = prompt
    done(choices[1])
  end
  titan.spaces()
  vim.wait(2000, function() return #Snacks.picker.get() > 0 end)
  local picker = Snacks.picker.get()[1]
  check(picker and tostring(picker.title):find("x/d", 1, true) and tostring(picker.title):find("delete", 1, true),
    "with Snacks, the Spaces list's title says x/d delete: " .. tostring(picker and picker.title))
  vim.wait(1000, function() return picker and #picker:items() == 2 end)
  vim.cmd("stopinsert")
  vim.wait(200)
  vim.api.nvim_feedkeys("x", "mx", false)
  vim.wait(2000, function() return #sent > 0 end)
  vim.wait(1000, function() return #Snacks.picker.get() > 0 end)
  local again = Snacks.picker.get()[1]
  check(asked[1] == "Titan · Delete Space dark-mode?" and vim.deep_equal(sent, { { op = "delete_space", space = "sp1", worktree = false } }),
    "x on a row asks to delete that Space: " .. vim.inspect(asked))
  check(again and #again:items() == 1 and #C.spaces == 1, "and the list is back without it")
  if again then again:close() end
  titan.config.ask = default_ask
end
if not only or only == "snacks" then
  snacks_keys()
end

if failed > 0 then
  print(failed .. " failed")
  os.exit(1)
end
print("all passed")
