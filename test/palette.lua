-- Where titan.nvim asks (Rex's palette under neorex, else vim.ui), and what,
-- headless, without titand.
-- nvim --headless -u NONE -l test/palette.lua [neorex|elsewhere|stays]   (all without)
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
      done(items[answers[#asked] or 0])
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
end
if not only or only == "stays" then
  vim.g.neorex = true
  stays()
end
if not only or only == "elsewhere" then
  vim.g.neorex = nil
  everything("Neovim", "outside neorex")
  -- `neorex = false` in the setup turns neorex's ways off, these too.
  vim.g.neorex = true
  titan.config.neorex = false
  everything("Neovim", "with neorex = false")
end

if failed > 0 then
  print(failed .. " failed")
  os.exit(1)
end
print("all passed")
