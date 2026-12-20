-- What :Titan end asks and where, headless, without titand.
-- nvim --headless -u NONE -l test/end.lua [neorex|elsewhere]   (both without)
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.rtp:prepend(here)
local titan = require("titan")
local C = titan._state()
local failed = 0
local function check(ok, what)
  print((ok and "ok   " or "FAIL ") .. what)
  if not ok then failed = failed + 1 end
end

-- Asks with a session in view and answers `choice`: where it asked, what,
-- and whether the session was ended. The answer comes with another window
-- in focus, as Rex's palette's can.
local function ask(choice)
  local got = { where = {} }
  local function picker(name)
    return function(items, opts, done)
      got.where[#got.where + 1] = name
      got.items, got.prompt = items, opts.prompt
      vim.cmd("new")
      done(choice)
    end
  end
  package.loaded["neorex.ui"] = { select = picker("Rex") }
  vim.ui.select = picker("Neovim")
  C.request = function(_, msg) got.request = msg end
  vim.cmd("silent! only | enew")
  local closed = false
  C.feeds = { s1 = { key = "s1", buf = vim.api.nvim_get_current_buf(), close = function() closed = true end } }
  titan.end_session()
  got.ended = closed and C.feeds.s1 == nil and vim.deep_equal(got.request, { op = "end", session = "s1" })
  got.kept = not closed and C.feeds.s1 ~= nil and got.request == nil
  return got
end

local function run(where, name)
  local no, keep, yes = ask(nil), ask("Keep it"), ask("End it")
  check(vim.deep_equal(yes.where, { where }), name .. ", :Titan end asks once, in " .. where .. "'s list: " .. vim.inspect(yes.where))
  check(vim.deep_equal(yes.items, { "End it", "Keep it" }) and yes.prompt == "End this session?",
    name .. ", the question and its answers: " .. tostring(yes.prompt) .. " " .. table.concat(yes.items or {}, " / "))
  check(no.kept, name .. ", closing the list keeps the session")
  check(keep.kept, name .. ", \"Keep it\" keeps the session")
  check(yes.ended, name .. ", \"End it\" ends the session asked about")
end

local only = arg[1]
if only ~= "elsewhere" then
  vim.g.neorex = true
  run("Rex", "under neorex")
end
if only ~= "neorex" then
  vim.g.neorex = nil
  run("Neovim", "outside neorex")
  -- `neorex = false` in the setup turns neorex's ways off, this one too.
  vim.g.neorex = true
  titan.config.neorex = false
  run("Neovim", "with neorex = false")
end

if failed > 0 then
  print(failed .. " failed")
  os.exit(1)
end
print("all passed")
