-- Claude's questions with neorex's own vim.ui replacements in place (the
-- neorex titan.nvim pins, :Titan tools; else the PATH's), and a stand-in for
-- the `rex` command they ask through. Headless, without titand.
-- nvim --headless -u NONE -l test/neorex.lua [input|select|keeps]   (all without)
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
local exe = vim.uv.fs_realpath(require("titan.tools").path("neorex") or vim.fn.exepath("neorex"))
local runtime = exe and vim.fs.joinpath(vim.fs.dirname(vim.fs.dirname(exe)), "share/neorex/runtime")
if not runtime or not vim.uv.fs_stat(runtime .. "/lua/neorex/ui.lua") then
  print("FAIL neorex isn't installed: run :Titan tools in Neovim first")
  os.exit(1)
end
vim.opt.rtp:append(runtime)
vim.g.neorex = true

local titan = require("titan")
local Q = require("titan.questions")
local C = titan._state()
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end

-- `rex`: writes down each prompt, and answers the first row or "from Rex".
local tmp = vim.fn.tempname()
vim.fn.mkdir(tmp, "p")
vim.fn.writefile({
  "#!/bin/sh",
  "q=$(cat); printf '%s\\n' \"$q\" >> '" .. tmp .. "/asked'",
  "case $q in",
  [[*'"kind":"input"'*) echo '{"result":{"text":"from Rex"}}' ;;]],
  [[*) echo '{"result":{"ids":["1"]}}' ;;]],
  "esac",
}, tmp .. "/rex")
vim.uv.fs_chmod(tmp .. "/rex", 493)
require("neorex.prompt").rex = tmp .. "/rex"

-- What was asked since the last time, "Rex: title" or "Neovim: prompt".
local asked = {}
local function took()
  local all = asked
  if vim.uv.fs_stat(tmp .. "/asked") then
    for _, l in ipairs(vim.fn.readfile(tmp .. "/asked")) do
      all[#all + 1] = "Rex: " .. vim.json.decode(l).args.prompt.title
    end
    vim.fn.delete(tmp .. "/asked")
  end
  asked = {}
  return all
end

-- Neovim's own picker and input: `pick` is the row to choose, by its text.
local picks = {}
local function own_select(items, opts, done)
  asked[#asked + 1] = "Neovim: " .. opts.prompt
  local want = table.remove(picks, 1)
  for _, i in ipairs(items) do
    if opts.format_item(i):find(want, 1, true) then
      return done(i)
    end
  end
  done(nil)
end
local function own_input(opts, done)
  asked[#asked + 1] = "Neovim: " .. opts.prompt
  done("typed in Neovim")
end

local ui = require("neorex.ui")
local builtin = { select = vim.ui.select, input = vim.ui.input }
-- Neovim as someone has it: their picker and input, then neorex's in place
-- of those `rex` names, put there by neorex itself.
local function neovim(rex, select, input)
  ui.set("select", false)
  ui.set("input", false)
  vim.ui.select, vim.ui.input = select or own_select, input or own_input
  for _, name in ipairs(rex) do
    ui.set(name, true)
  end
  took()
end

local function questions(list, chosen)
  picks = chosen or {}
  local got, over
  Q.ask(list, function(answers) got, over = answers, true end)
  vim.wait(5000, function() return over end)
  return got, took()
end

-- A session asking to run a command, as titand's socket brings it.
local n = 0
local function shell(pick)
  n = n + 1
  picks = { pick }
  local sock = ("%s/%d.sock"):format(tmp, n)
  local server = vim.uv.new_pipe(false)
  assert(server:bind(sock))
  server:listen(1, function()
    local client = vim.uv.new_pipe(false)
    server:accept(client)
    client:write(vim.json.encode({ type = "ask", ask = n, text = "S1 wants to run `npm test`" }) .. "\n")
  end)
  titan.config.socket = sock
  local answer
  C.request = function(_, m) if m.op == "answer" then answer = m.answer end end
  titan.connect()
  vim.wait(5000, function() return answer ~= nil end)
  C.pipe = nil
  return answer, took()
end

local function same(a, b, what)
  check(vim.deep_equal(a, b), what .. ": " .. vim.inspect(a, { newline = " ", indent = "" }))
end

local name = { header = "Name", question = "What should it be called?", options = {} }
local db = { question = "Which database?", options = { { label = "SQLite" }, { label = "Postgres" } } }
local tests = { question = "Which checks?", multi = true, options = { { label = "Unit" }, { label = "Lint" } } }

local function typed_answers(with)
  local got, where = questions({ name })
  same(where, { "Neovim: Name: What should it be called? " }, with .. ", a question without options is typed in Neovim")
  same(got, { [name.question] = "typed in Neovim" }, "and what was typed there is the answer")
  got, where = questions({ db }, { "Something else" })
  same(where, { "Neovim: Which database?", "Neovim: Which database? " }, with .. ", \"Something else…\" is typed in Neovim")
  same(got, { [db.question] = "typed in Neovim" }, "and is the answer")
  got, where = questions({ tests }, { "Something else", "Unit", "Done" })
  check(#where == 4 and not table.concat(where):find("Rex:"), with .. ", so it is in a pick-any question: " .. vim.inspect(where))
  same(got, { [tests.question] = "Unit, typed in Neovim" }, "with what was picked beside it")
end

local function input()
  neovim({ "input" })
  typed_answers("with neorex's vim.ui.input")
  check(ui.active("input"), "neorex's vim.ui.input is still in place after")

  -- As Neovim starts: a plugin puts its input over neorex's, neorex takes
  -- it back at UIEnter. The plugin's is the one Claude's questions use.
  neovim({ "input" })
  vim.ui.input = function(_, done) asked[#asked + 1] = "Plugin"; done("typed in the plugin") end
  vim.api.nvim_exec_autocmds("UIEnter", {})
  vim.wait(1000, function() return ui.active("input") end)
  check(ui.active("input"), "neorex took vim.ui.input back from a plugin")
  local got, where = questions({ name })
  same({ where, got }, { { "Plugin" }, { [name.question] = "typed in the plugin" } }, "that plugin's input takes the answer")

  -- Nothing set up: Neovim's built-in input and list.
  neovim({ "input", "select" }, builtin.select, builtin.input)
  local input_was, list_was = vim.fn.input, vim.fn.inputlist
  vim.fn.input = function() asked[#asked + 1] = "built-in input"; return "typed" end
  vim.fn.inputlist = function() asked[#asked + 1] = "built-in list"; return 3 end
  got, where = questions({ db })
  vim.fn.input, vim.fn.inputlist = input_was, list_was
  same({ where, got }, { { "built-in list", "built-in input" }, { [db.question] = "typed" } }, "with no picker set up, Neovim's built-in ones ask")

  titan.config.neorex = false
  neovim({ "input" })
  typed_answers("with neorex = false too")
  titan.config.neorex = true
end

local function select()
  neovim({ "select", "input" })
  typed_answers("with neorex's vim.ui.select and input")
  local got, where = questions({ db, tests }, { "Postgres", "Lint", "Done" })
  same(got, { [db.question] = "Postgres", [tests.question] = "Lint" }, "lists are answered in Neovim")
  check(#where == 3 and not table.concat(where):find("Rex:"), "none of them in Rex: " .. vim.inspect(where))
  got, where = shell("Deny")
  same({ got, where }, { "deny", { "Neovim: Titan · S1 wants to run `npm test`" } }, "a session asking to run a command is asked in Neovim")
  got, where = shell("Allow once")
  same({ got, #where }, { "once", 1 }, "and allowed there")
  check(ui.active("select") and ui.active("input"), "neorex's vim.ui is still in place after")
end

-- What was so already, and stays.
local function keeps()
  neovim({ "input", "select" })
  questions({ db }, { "Something else" })
  local got
  vim.ui.input({ prompt = "Rename to: " }, function(t) got = t end)
  vim.wait(5000, function() return got end)
  same({ got, took() }, { "from Rex", { "Rex: Rename to" } }, "after a question, any other vim.ui.input still asks in Rex")
  got = nil
  vim.ui.select({ "a", "b" }, { prompt = "Code action" }, function(i) got = i end)
  vim.wait(5000, function() return got end)
  same({ got, took() }, { "a", { "Rex: Code action" } }, "and any other vim.ui.select")

  C.feeds = { s1 = { key = "s1", buf = vim.api.nvim_get_current_buf(), status = { title = "Old" } } }
  local sent
  C.request = function(_, m) sent = m end
  titan.rename()
  vim.wait(5000, function() return sent end)
  same({ sent, #took() }, { { op = "rename", session = "s1", title = "from Rex" }, 1 }, ":Titan rename still asks in Rex")
  C.feeds = {}

  -- Their own, put over neorex's after startup.
  neovim({ "input" })
  vim.ui.input = function(_, done) asked[#asked + 1] = "Later"; done("mine") end
  local answer, where = questions({ name })
  same({ where, answer }, { { "Later" }, { [name.question] = "mine" } }, "an input set up after neorex's is used")

  neovim({ "select" })
  local ask = titan.config.ask
  titan.config.ask = function(_, choices, done) asked[#asked + 1] = "ask"; done(choices[1]) end
  same({ shell("") }, { "once", { "ask" } }, "a setup's own `ask` still asks about commands")
  titan.config.ask = ask
end

local only = arg[1]
for _, part in ipairs({ { "input", input }, { "select", select }, { "keeps", keeps } }) do
  if not only or only == part[1] then
    part[2]()
  end
end
vim.fn.delete(tmp, "rf")
if failed > 0 then
  print(failed .. " failed")
  os.exit(1)
end
print("all passed")
