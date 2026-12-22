-- :Titan and what it takes. Each subcommand loads its part when first run.

local Config = require("titan.config")

-- The function `name` of titan.`module`.
local function from(module, name, ...)
  local given = { ... }
  return function(rest)
    local f = require("titan." .. module)[name]
    if #given > 0 then
      return f(given[1], rest)
    end
    return f(rest)
  end
end

-- Subcommand -> what it does, given what follows it.
local subs = {
  new = from("sessions", "new"),
  next = from("sessions", "next"),
  close = from("sessions", "close"),
  ["end"] = from("sessions", "end_session"),
  rename = from("sessions", "rename"),
  model = from("sessions", "set", "model"),
  effort = from("sessions", "set", "effort"),
  mode = from("sessions", "set", "mode"),
  stats = function()
    print(vim.inspect(require("titan.sessions").stats()))
  end,
  read = from("share", "read"),
  export = from("share", "export", "export"),
  copy = from("share", "export", "copy"),
  share = from("share", "export", "share"),
  continue = from("share", "continue_shared"),
  inbox = from("inbox", "open"),
  workers = from("workers", "open"),
  workflows = from("workflows", "open"),
  mcp = from("mcp", "open"),
  spaces = function(_, how)
    require("titan.spaces").spaces(nil, how)
  end,
  -- :Titan space (or space new): a new Space; delete; <n>, next, prev, last: go to one.
  space = function(rest, how)
    if rest == "delete" then
      require("titan.spaces").delete_space()
    elseif rest == "" or rest == "new" then
      require("titan.spaces").new_space()
    elseif rest:match("^%d+$") then
      require("titan.tabs").go(tonumber(rest), how)
    elseif rest == "next" or rest == "prev" or rest == "last" then
      require("titan.tabs")[rest]()
    else
      vim.notify("Titan: no :Titan space " .. rest, vim.log.levels.ERROR)
    end
  end,
  side = from("side", "side"),
  board = from("spaces", "board"),
  note = from("notes", "open"),
  browse = function(url)
    url = url ~= "" and url or vim.fn.expand("<cfile>")
    if not url:match("^%a[%w+.-]*://") then
      url = "http://" .. url
    end
    vim.ui.open(url)
  end,
  build = function()
    require("titan.build").build()
  end,
  restart = from("client", "restart"),
  tools = function()
    require("titan.tools").run(true)
  end,
}

-- The keys space_keys = true sets, as { mode, lhs }, to take away again.
local mapped = {}

-- <C-1>..<C-9> go to Space 1..9, <C-,> and <C-.> to the one before and
-- after, <C-`> back to the last one: in normal, insert and terminal mode,
-- when space_keys is true. Taken away again when a later setup() turns it off.
local function space_keys()
  for _, m in ipairs(mapped) do
    pcall(vim.keymap.del, m[1], m[2])
  end
  mapped = {}
  if not Config.values.space_keys then
    return
  end
  local function map(lhs, desc, run)
    for _, mode in ipairs({ "n", "i", "t" }) do
      vim.keymap.set(mode, lhs, function()
        run(require("titan.tabs"))
      end, { desc = desc })
      mapped[#mapped + 1] = { mode, lhs }
    end
  end
  for n = 1, 9 do
    map(("<C-%d>"):format(n), "Titan: Space " .. n, function(tabs)
      tabs.go(n)
    end)
  end
  map("<C-,>", "Titan: the Space before", function(tabs)
    tabs.prev()
  end)
  map("<C-.>", "Titan: the next Space", function(tabs)
    tabs.next()
  end)
  map("<C-`>", "Titan: back to the last Space", function(tabs)
    tabs.last()
  end)
end

local function starting(words, lead)
  return vim.tbl_filter(function(s)
    return s:find(lead, 1, true) == 1
  end, words)
end

-- :Titan space next|prev|last and :Titan board go to a Space's own tab
-- page (the board: the one in view's), whatever :tab or :vert says.
local function goes_to_tab(sub, rest)
  return sub == "board" or (sub == "space" and (rest == "next" or rest == "prev" or rest == "last"))
end

-- Makes the :Titan command, and the Space keys when they are on.
return function()
  space_keys()
  vim.api.nvim_create_user_command("Titan", function(o)
    local sub, rest = o.args:match("^(%S*)%s*(.*)$")
    -- :tab Titan, :vert Titan, :split Titan: a place of its own first;
    -- not for those that go to a Space's own tab page, which would leave
    -- that place empty behind.
    local before = vim.api.nvim_get_current_win()
    if goes_to_tab(sub, rest) then
      -- no place made
    elseif o.smods.tab ~= -1 then
      -- Under neorex (one tab page) a pane beside instead of a tab.
      vim.cmd(Config.neorex() and "botright vnew" or "tabnew")
    elseif o.smods.vertical then
      vim.cmd("vsplit")
    elseif o.smods.horizontal or o.smods.split ~= "" then
      vim.cmd("split")
    end
    if sub == "" then
      -- The place made for it goes again when nothing came to it: the
      -- list closed, or the session picked was already open elsewhere.
      local made = vim.api.nvim_get_current_win()
      local empty = made ~= before and vim.api.nvim_win_get_buf(made) or nil
      return require("titan.sessions").pick(function()
        vim.schedule(function()
          if empty and vim.api.nvim_win_is_valid(made) and vim.api.nvim_win_get_buf(made) == empty
            and vim.api.nvim_buf_get_name(empty) == "" and not vim.bo[empty].modified
            and #vim.api.nvim_list_wins() > 1 then
            pcall(vim.api.nvim_win_close, made, false)
            if #vim.fn.win_findbuf(empty) == 0 then
              pcall(vim.api.nvim_buf_delete, empty, {})
            end
          end
        end)
      end, { here = made ~= before })
    end
    local f = subs[sub]
    if not f then
      return vim.notify("Titan: no :Titan " .. sub, vim.log.levels.ERROR)
    end
    -- The place made for it, for the subcommands that open a Space there.
    local how = vim.api.nvim_get_current_win() ~= before and { here = true, tab = o.smods.tab ~= -1 and not Config.neorex() } or nil
    f(rest, how)
  end, {
    nargs = "*",
    complete = function(lead, line)
      if line:match("^%S+%s+new%s") then
        return vim.fn.getcompletion(lead, "dir")
      elseif line:match("^%S+%s+continue%s") then
        return vim.fn.getcompletion(lead, "file")
      elseif line:match("^%S+%s+side%s") then
        return starting({ "left", "right" }, lead)
      elseif line:match("^%S+%s+space%s") then
        return starting({ "delete", "last", "new", "next", "prev" }, lead)
      end
      return starting(vim.tbl_keys(subs), lead)
    end,
  })
end
