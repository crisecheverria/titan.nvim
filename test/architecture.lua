-- lua/titan/README.md says how the modules are layered; this checks that they
-- are. Headless, without titand.
-- nvim --headless -u NONE -l test/architecture.lua
local here = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
local dir = here .. "/lua/titan"
local MOST_LINES = 500
local failed = 0
local function check(wrong, what)
  print((#wrong == 0 and "ok   " or "FAIL ") .. what)
  for _, w in ipairs(wrong) do print("       " .. w) end
  if #wrong > 0 then failed = failed + 1 end
end

-- The README's tables: module -> its layer.
local layer, listed, twice, now = {}, {}, {}, nil
local readme = vim.uv.fs_stat(dir .. "/README.md") and vim.fn.readfile(dir .. "/README.md") or {}
for _, l in ipairs(readme) do
  if l:match("^## ") then now = tonumber(l:match("^## (%d+)%.")) end
  local name = now and l:match("^| `([%w_.]+)` |")
  if name then
    if layer[name] then twice[#twice + 1] = name .. " is listed twice" end
    layer[name], listed[#listed + 1] = now, name
  end
end
check(#listed == 0 and { "lua/titan/README.md lists no modules" } or twice, "the architecture is written down, each module once")

-- The modules there are: name -> its lines.
local modules = {}
for file in vim.fs.dir(dir, { depth = 3 }) do
  if file:match("%.lua$") then
    modules[file:gsub("%.lua$", ""):gsub("/", ".")] = vim.fn.readfile(dir .. "/" .. file)
  end
end
local missing = {}
for name in pairs(modules) do
  if not layer[name] then missing[#missing + 1] = name .. " isn't in lua/titan/README.md" end
end
for _, name in ipairs(listed) do
  if not modules[name] then missing[#missing + 1] = name .. " is listed but isn't there" end
end
table.sort(missing)
check(missing, "it lists every module, and no other")

-- What each module uses, loaded at once or when needed, comments aside.
-- init.lua and command.lua name theirs as from("sessions", ...).
local uses, face = {}, {}
for name, lines in pairs(modules) do
  uses[name] = {}
  for n, l in ipairs(lines) do
    l = l:gsub("%-%-.*$", "")
    for used in l:gmatch([[require%(?%s*["']titan%.([%w_.]+)["']%)]]) do uses[name][used] = n end
    for used in l:gmatch([[from%("([%w_.]+)"]]) do uses[name][used] = n end
    if l:match([[require%(?%s*["']titan["']%)]]) then face[#face + 1] = ("%s:%d"):format(name, n) end
  end
end
check(face, "none of them uses require(\"titan\"), which is for others")

local up = {}
for name, used in pairs(uses) do
  for other, n in pairs(used) do
    if not modules[other] then
      up[#up + 1] = ("%s:%d uses %s, which isn't there"):format(name, n, other)
    elseif layer[name] and layer[other] and layer[other] > layer[name] then
      up[#up + 1] = ("%s:%d (layer %d) uses %s (layer %d)"):format(name, n, layer[name], other, layer[other])
    end
  end
end
table.sort(up)
check(up, "each uses only its own layer and those under it")

local circles, state = {}, {}
local function visit(name, path)
  if state[name] == "done" then return end
  path[#path + 1] = name
  if state[name] == "open" then
    circles[#circles + 1] = table.concat(path, " -> ")
  else
    state[name] = "open"
    for other in pairs(uses[name] or {}) do visit(other, path) end
    state[name] = "done"
  end
  path[#path] = nil
end
for name in pairs(modules) do visit(name, {}) end
check(circles, "no two use each other in a circle")

-- Rule 3: what titand says goes up by listening. client.lua, and all it
-- reaches, is layer 1 and `build` (which `:Titan build` and starting titand
-- share), so it can call none of the modules that listen.
local reached, above = {}, {}
local function reach(name)
  if reached[name] then return end
  reached[name] = true
  for other, n in pairs(uses[name] or {}) do
    if other == "build" or layer[other] == 1 then
      reach(other)
    else
      above[#above + 1] = ("%s:%d uses %s (layer %s)"):format(name, n, other, tostring(layer[other]))
    end
  end
end
reach("client")
table.sort(above)
check(above, "client.lua reaches nothing above layer 1 but build: the rest listen")

-- Rule 4: a setting is read when it is needed. Config.values read at a
-- module's top level, outside any function, keeps what it was before
-- setup(); a module that keeps a setting takes it in
-- Config.apply(function(config) ... end), which runs again at each setup().
-- Only config.lua and the face (init.lua, for `require("titan").config = t`)
-- replace Config.values.
local OPEN = { ["function"] = "function", ["do"] = "block", ["if"] = "block", ["repeat"] = "block" }
-- The blocks open after the words of `text`, from those open before.
local function follow(stack, text)
  for word in text:gmatch("[%a_][%w_]*") do
    if OPEN[word] then
      stack[#stack + 1] = OPEN[word]
    elseif word == "end" or word == "until" then
      stack[#stack] = nil
    end
  end
  return stack
end
local function in_function(stack)
  return vim.tbl_contains(stack, "function")
end
local kept = {}
for name, lines in pairs(modules) do
  if name ~= "config" then
    -- require("titan.config") is written CONFIG, and so are the locals
    -- holding it.
    local alias = { "CONFIG" }
    local stack, long = {}, false
    for n, l in ipairs(lines) do
      -- Long strings (AppleScript, queries), strings and comments say nothing.
      if long then
        local close = l:find("]]", 1, true)
        if not close then goto next end
        l, long = l:sub(close + 2), false
      end
      l = l:gsub([[require%(?%s*["']titan%.config["']%s*%)?]], "CONFIG")
      l = l:gsub("%-%-.*$", ""):gsub('"[^"]*"', '""'):gsub("'[^']*'", "''")
      l = l:gsub("%[%[.-%]%]", '""')
      do
        local open = l:find("[[", 1, true)
        if open then l, long = l:sub(1, open - 1), true end
      end
      do
        local a = l:match("^%s*local%s+([%w_]+)%s*=%s*CONFIG%s*$")
        if a then alias[#alias + 1] = a end
      end
      for _, a in ipairs(alias) do
        local at = 1
        while true do
          local s, e = l:find(a .. ".values", at, true)
          if not s then break end
          if not l:sub(s - 1, s - 1):match("[%w_.]") and not l:sub(e + 1, e + 1):match("[%w_]") then
            if l:sub(e + 1):match("^%s*=[^=]") and name ~= "init" then
              kept[#kept + 1] = ("%s:%d replaces Config.values"):format(name, n)
            end
            if not in_function(follow(vim.deepcopy(stack), l:sub(1, s - 1))) then
              kept[#kept + 1] = ("%s:%d reads Config.values outside a function"):format(name, n)
            end
          end
          at = e + 1
        end
      end
      follow(stack, l)
      ::next::
    end
    if #stack ~= 0 or long then
      kept[#kept + 1] = ("%s: the check lost track of its blocks (%d open)"):format(name, #stack)
    end
  end
end
table.sort(kept)
check(kept, "settings are read when needed, or kept with Config.apply")

local long = {}
for name, lines in pairs(modules) do
  if #lines > MOST_LINES then long[#long + 1] = ("%s has %d lines"):format(name, #lines) end
end
table.sort(long)
check(long, ("none is over %d lines"):format(MOST_LINES))

if failed > 0 then
  print(failed .. " failed")
  os.exit(1)
end
print("all passed")
