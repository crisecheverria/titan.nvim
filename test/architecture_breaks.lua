-- test/architecture.lua fails when a rule is broken: each break below is
-- made in a copy of lua/titan, and the check is run on it. Headless.
-- nvim --headless -u NONE -l test/architecture_breaks.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
local failed = 0
local function check(wrong, what)
  print((wrong and "FAIL " or "ok   ") .. what)
  if wrong then
    print("       " .. wrong:gsub("\n", "\n       "))
    failed = failed + 1
  end
end

-- Runs the check on a copy of the plugin, with `edit(dir)` done to its
-- lua/titan first. Its exit code and what it printed.
local function run(edit)
  local w = vim.fn.tempname()
  vim.fn.mkdir(w .. "/test", "p")
  vim.system({ "cp", "-R", here .. "/lua", w .. "/lua" }):wait()
  vim.system({ "cp", here .. "/test/architecture.lua", w .. "/test/" }):wait()
  edit(w .. "/lua/titan")
  local r = vim.system({ vim.v.progpath, "--headless", "-u", "NONE", "-l", w .. "/test/architecture.lua" }):wait()
  vim.fn.delete(w, "rf")
  return r.code, (r.stdout or "") .. (r.stderr or "")
end

local function add(dir, file, line, at)
  local lines = vim.fn.readfile(dir .. "/" .. file)
  at = at or #lines + 1
  for i, l in ipairs(vim.split(line, "\n")) do
    table.insert(lines, at + i - 1, l)
  end
  vim.fn.writefile(lines, dir .. "/" .. file)
end

local function expect(what, edit, says)
  local code, out = run(edit)
  local wrong
  if code ~= 1 then
    wrong = "it exited " .. code
  else
    for _, s in ipairs(says) do
      if not out:find(s, 1, true) then wrong = "it didn't say " .. s end
    end
  end
  check(wrong and (wrong .. "\n" .. out), what)
end

local code, out = run(function() end)
check(code ~= 0 and out or nil, "as it is, the plugin passes")

-- Reads in a function, a one-line one too, are when they are needed.
code, out = run(function(dir)
  add(dir, "workers.lua", 'local function f() return require("titan.config").values.notify end')
  add(dir, "share.lua", "local function g()\n  if true then return require('titan.config').values.view end\nend")
end)
check(code ~= 0 and out or nil, "reading a setting in a function passes")

expect("a setting read at a module's top level fails", function(dir)
  add(dir, "sessions.lua", "local frame = Config.values.frame_ms", 6)
end, { "FAIL settings are read when needed", "sessions:6 reads Config.values outside a function" })

expect("a setting read at the top level through require fails", function(dir)
  add(dir, "share.lua", 'local follow = require("titan.config").values.follow_folder')
end, { "reads Config.values outside a function" })

expect("replacing Config.values outside config.lua and init.lua fails", function(dir)
  add(dir, "workers.lua", 'local function later() require("titan.config").values = {} end')
end, { "replaces Config.values" })

expect("client.lua using a layer 2 module other than build fails", function(dir)
  add(dir, "client.lua", 'local function later() return require("titan.list") end')
end, { "FAIL client.lua reaches nothing above layer 1 but build", "uses list (layer 2)" })

if failed > 0 then
  print(failed .. " failed")
  os.exit(1)
end
print("all passed")
